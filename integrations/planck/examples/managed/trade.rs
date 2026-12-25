use crate::{
    audit, check, evidence,
    input::LabInput,
    model::*,
    store::{ClientStore, connect, require_ready},
};
use pauli_planck::{
    CancelPlan, OrderRegistry, PaperClaims, PaperWriteOutcome, ReportJournal, TcpSession,
};
use riskrt_crypto::ledger::durable::{
    HaltReason,
    paper::{PaperAdmission, PaperCoordinator},
};
use riskrt_planck::dirac::DayProposal;
use riskrt_planck::{
    dirac::{DiracResult, ReplayReview, review_registered_day},
    gate::{
        CancelJournals, RiskSendDisposition, cancel_working, prepare_risk_send, send_risk_gated,
        unix_millis,
    },
    reconcile_registered,
};
use std::{fs, time::Instant};

const WINDOW_MS: u64 = 500;
fn dispatch(p: &DayProposal, base: u64, elapsed: u64) -> LabResult<()> {
    let at = base.checked_add(elapsed).ok_or("clock overflow")?;
    p.validate_replay(at)?;
    // Include a millisecond for the wall-clock conversion.
    let end = at
        .checked_add((WINDOW_MS + 1) * 1_000_000)
        .ok_or("clock overflow")?;
    p.validate_replay(end)?;
    Ok(())
}

pub fn review(
    c: &mut ClientStore,
    day: &Day,
    wire: u64,
    now: u64,
) -> LabResult<DiracResult<PaperAdmission>> {
    let scope = c.ids.scope();
    let market = independent_market(scope, 100u64.checked_add(wire).ok_or("wire overflow")?, now)?;
    Ok(review_registered_day(
        &mut c.paper,
        &c.registry,
        &c.reports,
        &day.p,
        market,
        ReplayReview {
            expected_scope: scope,
            wire_client_id: wire,
            expected_symbol_id: SYMBOL_ID,
            replay_now_ns: day.now,
            wall_now_seconds: now,
            clock: report_clock(),
            max_fee_usd_atoms: MAKER_FEE,
        },
    ))
}

struct Channel<'a> {
    paper: &'a mut PaperCoordinator,
    registry: &'a OrderRegistry,
    reports: &'a mut ReportJournal,
    claims: &'a mut PaperClaims,
    cancels: &'a mut pauli_planck::CancelClaims,
    role: Role<'a>,
    tcp: TcpSession<'a>,
}

fn channel<'a>(c: &'a mut ClientStore, r: Role<'a>, token: u64) -> LabResult<Channel<'a>> {
    r.verify(c)?;
    let tcp = connect(r.0.endpoint, &c.ids, Some(c.reports.checkpoint()), token)?;
    require_ready(&tcp, 0)?;
    check(
        tcp.checkpoint() == c.reports.checkpoint(),
        "changed checkpoint",
    )?;
    Ok(Channel {
        paper: &mut c.paper,
        registry: &c.registry,
        reports: &mut c.reports,
        claims: &mut c.claims,
        cancels: &mut c.cancels,
        role: r,
        tcp,
    })
}

impl Channel<'_> {
    fn send(&mut self, start: Instant) -> LabResult<()> {
        let plan = prepare_risk_send(
            self.paper,
            self.registry,
            self.reports,
            self.role.risk_order(),
            WINDOW_MS,
        )?;
        let confirmation = plan.confirmation();
        let approved = plan.approve(&confirmation)?;
        if let crate::base::Role::Maker(p) = self.role.1 {
            dispatch(
                p,
                self.role.0.dispatch_ns,
                u64::try_from(start.elapsed().as_nanos())?,
            )?;
        }
        let result = send_risk_gated(
            self.paper,
            &mut self.tcp,
            self.registry,
            self.reports,
            self.claims,
            approved,
        )?;
        check(
            result.disposition() == RiskSendDisposition::WriteCompleted,
            "send incomplete, retain hold",
        )
    }

    fn receive(&mut self) -> LabResult<()> {
        let observation = self.tcp.receive(self.reports)?;
        let n = observation.persistence?.ok_or("expected numbered report")?;
        let last = self.reports.reports().last().ok_or("missing report")?;
        if n != last.sequence
            || last.message != observation.message
            || evidence::validate_live_clock(last.message, evidence::wall_clock_ns()?).is_err()
        {
            self.paper
                .require_reconciliation(HaltReason::FillRejected)?;
            return Err("invalid persisted report".into());
        }
        reconcile_registered(
            self.paper,
            self.registry,
            self.reports,
            WIRE_ID,
            &self.role.approval_id(),
            report_clock(),
        )?;
        Ok(())
    }
}

pub fn execute(input: &LabInput, case: &Case, day: &Day) -> LabResult<()> {
    run(input, case, day, None)
}

/// Only Gate 3 supplies a stop barrier. Keep both sessions alive until the
/// runner has stopped the venue. Never fall through to a cancel on timeout.
pub fn run(
    input: &LabInput,
    case: &Case,
    day: &Day,
    barrier: Option<fn(&std::path::Path) -> LabResult<()>>,
) -> LabResult<()> {
    let root = &input.state_dir;
    fs::create_dir(root)?;
    let [buyer, seller] = case.roles(day);
    let [a, b] = input.tokens;
    let mut buy = ClientStore::create(root, buyer, input.endpoint, a)?;
    let mut sell = ClientStore::create(root, seller, input.endpoint, b)?;
    buyer.verify(&buy)?;
    seller.verify(&sell)?;
    buy.register(buyer)?;
    sell.register(seller)?;
    day.request(&buy, WIRE_ID)?;
    let start = Instant::now();
    let admission = review(&mut buy, day, WIRE_ID, unix_millis()? / 1000)??;
    check(
        admission.reservation.hold.held_usd_atoms == MAKER_INITIAL_HOLD
            && buy.paper.status()?.ledger.available_usd_atoms == case.cash() - MAKER_INITIAL_HOLD,
        "initial hold",
    )?;
    let mut maker = channel(&mut buy, buyer, a)?;
    maker.send(start)?;
    maker.receive()?;
    check(maker.reports.reports().len() == 1, "maker report count")?;
    evidence::verify_maker_working(&[maker.reports.reports()[0].message])?;
    let ask = sell.admit(seller)?;
    check(
        ask.reservation.hold.held_base_atoms == u128::from(TAKER_LOTS),
        "seller inventory hold",
    )?;
    let mut taker = channel(&mut sell, seller, b)?;
    taker.send(Instant::now())?;
    taker.receive()?;
    taker.receive()?;
    maker.receive()?;
    let partial = maker.paper.status()?.ledger;
    check(
        partial.cash_usd_atoms == case.cash() - TRADE_QUOTE
            && partial.held_usd_atoms == MAKER_PARTIAL_HOLD
            && partial
                .active_hold
                .is_some_and(|h| h.remaining_lots == u64::from(CANCEL_LOTS)),
        "partial accounting",
    )?;
    if let Some(stop) = barrier {
        return stop(root);
    }
    let cancel = CancelPlan::prepare(maker.claims, maker.registry, maker.reports, WIRE_ID, 3000)?;
    let confirmation = cancel.confirmation();
    let result = cancel_working(
        maker.paper,
        &mut maker.tcp,
        maker.registry,
        maker.reports,
        CancelJournals {
            submissions: maker.claims,
            cancellations: maker.cancels,
        },
        &buyer.risk_order(),
        cancel.approve(&confirmation)?,
    )?;
    result.persistence?;
    check(
        result.outcome == PaperWriteOutcome::WriteCompleted
            && maker.paper.status()?.ledger == partial,
        "cancel unconfirmed",
    )?;
    maker.receive()?;
    maker.tcp.close();
    taker.tcp.close();
    audit::write(
        root,
        "executed.json",
        &audit::receipt(case, day, &buy, &sell)?,
    )
}

#[test]
fn refuse_stale_or_expired_dispatch_even_after_valid_review() {
    let text = include_str!("../../../../../dirac/fixtures/gate1/day-sequence-2.json");
    let p =
        riskrt_planck::dirac::read_day_proposal(text, "paper-run-001", crate::fixture::ACCOUNT_ID)
            .unwrap();
    let now = 1_704_067_201_002_000_000;
    assert!(dispatch(&p, now, 0).is_ok());
    for at in [
        now - 2_000_000,
        now + 600_000_000,
        now + 1_000_000_000,
        p.valid_until_ns(),
        u64::MAX,
    ] {
        assert!(dispatch(&p, at, 0).is_err());
    }
    assert!(dispatch(&p, now, u64::MAX).is_err());
}
