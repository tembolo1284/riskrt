#![cfg(target_os = "linux")]
// Isolate process creation from tests reopening files with advisory locks.
#[path = "support/funding.rs"]
mod support;
use riskrt_crypto::funding::durable::{Failure, Series, Store};
use std::fs;

#[test]
fn partial_append_poisons_handle() {
    if std::env::var_os("RISKRT_FUND_CHILD").is_some() {
        let root = std::env::temp_dir().join(format!("riskrt-write-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let (a, b) = (root.join("one"), root.join("two"));
        let (c, mut p, mut m) = support::sample();
        for row in &mut p.rows {
            row.id = row.id.repeat(64)
        }
        for row in &mut m.rows {
            row.payment.id = row.payment.id.repeat(64);
            row.id = row.id.repeat(64)
        }
        let series = Series {
            history: 7,
            first: c.clone(),
        };
        let mut s = Store::create(&a, &b, series.clone()).unwrap();
        assert!(matches!(
            s.ingest(&c, 259200, &p, &m),
            Err(Failure::Storage(_))
        ));
        assert_eq!(fs::metadata(a.join("events.bin")).unwrap().len(), 512);
        assert!(matches!(s.view(), Err(Failure::Poisoned)));
        assert!(matches!(
            s.ingest(&c, 259200, &p, &m),
            Err(Failure::Poisoned)
        ));
        drop(s);
        assert!(Store::recover(&a, &b, series, 0, 259200).is_err());
        fs::remove_dir_all(root).unwrap();
        return;
    }
    let child=std::process::Command::new("bash")
 .args(["-c",r#"trap '' XFSZ && exec prlimit --fsize=512 -- "$1" --exact partial_append_poisons_handle"#,"child"])
 .arg(std::env::current_exe().unwrap()).env_remove("BASH_ENV").env("RISKRT_FUND_CHILD","1").output().unwrap();
    assert!(child.status.success(), "{child:?}");
}
