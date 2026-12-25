#[path = "pool_disk.rs"]
mod disk;
pub use disk::{Temp, release, setup};
use riskrt_crypto::collateral::durable::Checkpoint;
use std::fs;

pub struct Lab {
    pub primary: Temp,
    pub archive: Temp,
    pub cp: Checkpoint,
}

impl Lab {
    pub fn new() -> Self {
        let archive = Temp::new();
        let cp = Checkpoint::new(&archive.0, 73).unwrap();
        Self {
            primary: Temp::new(),
            archive,
            cp,
        }
    }
    pub fn bytes(&self) -> [Vec<u8>; 3] {
        let [c, r] = disk::bytes(&self.primary.0);
        [
            c,
            r,
            fs::read(self.archive.0.join("checkpoints.bin")).unwrap(),
        ]
    }
}
