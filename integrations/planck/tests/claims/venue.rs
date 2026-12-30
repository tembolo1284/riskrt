//! Real Pauli claims. Only this test process owns the loopback peer.
use super::*;
use pauli_planck::{PaperWriteOutcome, TcpSession};
use planck_wire::{LoginAccepted, LoginRequest, Message, NewOrder, OrderAccepted};
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

impl Lab {
    pub fn send(&self, role: Role, plan: PaperPlan, ack: Option<u64>) {
        let dir = self.dir(role);
        let ids = self.ids(role);
        let mut reports = ReportJournal::recover(&dir.join("reports.journal"), &ids).unwrap();
        let orders = OrderRegistry::recover(&dir.join("orders.journal"), &ids, &reports).unwrap();
        let mut claims =
            PaperClaims::recover(&dir.join("claims.journal"), &orders, &reports).unwrap();
        let expected = *orders.get(1).unwrap().wire();
        let peer = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = peer.local_addr().unwrap();
        let timeout = Duration::from_secs(5);
        let server = thread::spawn(move || {
            let (mut s, _) = peer.accept().unwrap();
            s.set_read_timeout(Some(timeout)).unwrap();
            let mut bytes = [0; LoginRequest::SIZE];
            s.read_exact(&mut bytes).unwrap();
            let req = LoginRequest::decode(&bytes).unwrap();
            assert_eq!(req.known, fixture::VENUE);
            assert_eq!(req.epoch, 100);
            let login = LoginAccepted {
                session_id: req.client_id as u16,
                epoch: 100,
                next_report: 1,
                live_from: 1,
                last_client_order_id: 0,
                idle_timeout_ms: 0,
                venue: fixture::VENUE,
            };
            s.write_all(&login.to_bytes()).unwrap();
            let mut bytes = [0; NewOrder::SIZE];
            s.read_exact(&mut bytes).unwrap();
            assert_eq!(NewOrder::decode(&bytes).unwrap(), expected);
            if let Some(order_id) = ack {
                let timestamp = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
                    .try_into()
                    .unwrap();
                s.write_all(
                    &OrderAccepted {
                        timestamp,
                        client_order_id: 1,
                        order_id,
                    }
                    .to_bytes(),
                )
                .unwrap();
            }
            assert_eq!(s.read(&mut [0]).unwrap(), 0);
        });
        let mut tcp =
            TcpSession::connect(address, &ids, Some(reports.checkpoint()), 99, timeout).unwrap();
        let confirmation = plan.confirmation();
        let result = tcp
            .submit_paper(
                &orders,
                &reports,
                &mut claims,
                plan.approve(&confirmation).unwrap(),
            )
            .unwrap();
        result.persistence.unwrap();
        assert_eq!(result.outcome, PaperWriteOutcome::WriteCompleted);
        if ack.is_some() {
            assert_eq!(
                tcp.receive(&mut reports).unwrap().persistence.unwrap(),
                Some(1)
            )
        }
        tcp.close();
        server.join().unwrap();
    }
}
