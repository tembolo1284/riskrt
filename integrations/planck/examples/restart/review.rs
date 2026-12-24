//! No transport. Keep the observed registry immutable for offline verification.
use crate::{audit, check, decision, model::*, store::ClientStore};
use pauli_planck::{OrderRegistry, ReportJournal};
use riskrt_planck::verify_intent;
use std::{
    fs::{self, File},
    path::Path,
};

pub fn decide(dir: &Path, case: &Case, first: &Day, next: &Day) -> LabResult<()> {
    let buyer = case.roles(first)[0];
    let root = dir.join(buyer.directory());
    let orders = root.join("decision.orders");
    let mut c = ClientStore::recover(dir, buyer)?;
    let mut file = File::create_new(&orders)?;
    std::io::copy(&mut File::open(root.join("resume.orders"))?, &mut file)?;
    file.sync_all()?;
    drop(file);
    File::open(&root)?.sync_all()?;
    c.reports = ReportJournal::recover(&root.join("resume.reports"), &c.ids)?;
    c.registry = OrderRegistry::recover(&orders, &c.ids, &c.reports)?;
    let mut result = decision::decide(&mut c, case, first, next)?;
    result["review_epoch"] = c.reports.checkpoint().epoch().get().into();
    let status = c.paper.status()?;
    let id = next.p.approval_id();
    let saved = c.paper.approval(&id)?;
    drop(c);
    let reopened = ClientStore::recover(dir, buyer)?;
    let reports = ReportJournal::recover(&root.join("resume.reports"), &reopened.ids)?;
    let registry = OrderRegistry::recover(&orders, &reopened.ids, &reports)?;
    check(
        reopened.paper.status()? == status
            && reopened.paper.approval(&id)? == saved
            && reopened.claims.len() == 1
            && !reopened.claims.is_claimed(2)
            && registry.len() == 2
            && registry.get(2).is_some()
            && fs::metadata(&orders)?.len() > 0,
        "second decision changed",
    )?;
    if let Some(a) = saved {
        let book = pauli_planck::ReconciledBook::rebuild(&registry, &reports)?;
        verify_intent(&book, 2, &a.admission.intent, report_clock())?;
    }
    audit::write(dir, "sequence-7.json", &result)
}
