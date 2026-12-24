use crate::{
    audit, check, decision,
    input::LabInput,
    model::*,
    store::{ClientStore, connect, require_ready},
};
use pauli_planck::{ReportCheckpoint, ReportJournal};
use riskrt_planck::reconcile_registered;
use std::{fs, num::NonZeroU64};

fn redeliver(c: &mut ClientStore, input: &LabInput, role: Role<'_>, token: u64) -> LabResult<()> {
    role.verify(c)?;
    let cp = c.reports.checkpoint();
    let first = ReportCheckpoint::new(
        cp.scope().clone(),
        cp.client_id(),
        cp.epoch(),
        NonZeroU64::MIN,
    )?;
    let mut tcp = connect(input.endpoint, &c.ids, Some(&first), token)?;
    let file = input
        .state_dir
        .join(role.directory())
        .join("redelivery.journal");
    let mut copy = ReportJournal::create(&file, &c.ids, &first)?;
    // Read precisely the persisted prefix. Anything missing, different or extra blocks review.
    for old in c.reports.reports() {
        check(!tcp.replay_complete(), "short replay")?;
        let new = tcp.receive(&mut copy)?;
        check(
            new.persistence? == Some(old.sequence) && new.message == old.message,
            "report replay differs",
        )?;
    }
    require_ready(&tcp, WIRE_ID)?;
    check(
        tcp.checkpoint() == cp && copy.checkpoint() == cp && copy.reports() == c.reports.reports(),
        "replay boundary mismatch",
    )?;
    tcp.close();
    let before = c.paper.status()?;
    for reports in [&copy, &c.reports] {
        let result = reconcile_registered(
            &mut c.paper,
            &c.registry,
            reports,
            WIRE_ID,
            &role.approval_id(),
            report_clock(),
        )?;
        check(
            result.newly_committed_records == 0
                && result.observed_fills == 1
                && result.terminal_reconciled
                && result.status == before,
            "duplicate changed ledger",
        )?;
    }
    Ok(())
}

pub fn recover(input: &LabInput, case: &Case, first: &Day, next: &Day) -> LabResult<()> {
    let root = &input.state_dir;
    let [buyer, seller] = case.roles(first);
    let mut buy = ClientStore::recover(root, buyer)?;
    let mut sell = ClientStore::recover(root, seller)?;
    redeliver(&mut buy, input, buyer, input.tokens[0])?;
    redeliver(&mut sell, input, seller, input.tokens[1])?;
    audit::write(
        root,
        "recovered.json",
        &audit::receipt(case, first, &buy, &sell)?,
    )?;
    check(
        fs::read(root.join("executed.json"))? == fs::read(root.join("recovered.json"))?,
        "receipt changed on recovery",
    )?;
    let report = decision::decide(&mut buy, case, first, next)?;
    let after = buy.paper.status()?;
    let approval = buy.paper.approval(&next.p.approval_id())?;
    drop(buy);
    let reopened = ClientStore::recover(root, buyer)?;
    check(
        reopened.paper.status()? == after
            && reopened.paper.approval(&next.p.approval_id())? == approval
            && reopened.claims.len() == 1
            && !reopened.claims.is_claimed(2),
        "sequence 7 recovery mismatch",
    )?;
    // Verify the venue still knows only wire ID 1, even after allocating ID 2.
    let cp = reopened.reports.checkpoint();
    let mut tcp = connect(input.endpoint, &reopened.ids, Some(cp), input.tokens[0])?;
    require_ready(&tcp, 1)?;
    check(tcp.checkpoint() == cp, "unexpected late reports")?;
    tcp.close();
    audit::write(root, "sequence-7.json", &report)
}
