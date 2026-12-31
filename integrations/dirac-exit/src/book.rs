//! Whole-lot checks for one synthetic position.
//! No strategy or order calls.

use serde_json::{Value, json};

type R<T> = Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    Gap,
    Unresolved,
    Breach,
    Review,
}

impl Guard {
    pub fn blocks_increase(self) -> bool {
        self != Self::Review
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Book {
    pub id: u64,
    now: u64,
    entry: &'static str,
    bought: u64,
    sold: u64,
    taken: u64,
    generation: u64,
    group: &'static str,
    phase: &'static str,
    held: u64,
    protected: u64,
    since: u64,
    elapsed: u64,
    breached: bool,
    sequence: u64,
    observed: u64,
}

fn num(x: &str) -> R<u64> {
    let n = x.parse::<u64>().map_err(|_| "number")?;

    if n > 1_000_000_000_000_000 || n.to_string() != x {
        return Err("number");
    }

    Ok(n)
}

impl Book {
    pub fn start() -> Self {
        Self {
            id: 0,
            now: 1_704_067_200_000,
            entry: "working",
            bought: 0,
            sold: 0,
            taken: 0,
            generation: 0,
            group: "none",
            phase: "none",
            held: 0,
            protected: 0,
            since: 0,
            elapsed: 0,
            breached: false,
            sequence: 0,
            observed: 0,
        }
    }

    fn open(self) -> u64 {
        self.bought - self.sold
    }

    fn short(self) -> u64 {
        self.open() - self.protected
    }

    fn closed(self) -> bool {
        self.entry == "done" && self.open() == 0 && self.phase == "none"
    }

    pub fn guard(self) -> Guard {
        if self.breached {
            Guard::Breach
        } else if self.short() > 0 {
            Guard::Gap
        } else if matches!(self.phase, "unknown" | "canceling") {
            Guard::Unresolved
        } else {
            Guard::Review
        }
    }

    // A freeze never prevents recording an actual late fill.
    pub fn next(mut self, line: &str) -> R<Self> {
        if line.len() > 256 {
            return Err("command");
        }

        let mut it = line.split(' ');

        let id = num(it.next().ok_or("id")?)?;
        let t = num(it.next().ok_or("time")?)?;
        let op = it.next().ok_or("op")?;

        let args = it.map(num).collect::<R<Vec<_>>>()?;

        if id <= self.id || t < self.now {
            return Err("sequence");
        }

        if self.since != 0 {
            self.elapsed += t - self.now;
            self.breached |= t - self.since >= 10;
        }

        self.now = t;
        self.id = id;

        match (op, args.as_slice()) {
            ("buy", &[n]) if self.entry != "done" && n > 0 && n <= 100 - self.bought => {
                self.bought += n;

                if self.bought == 100 {
                    self.entry = "done";
                }
            }

            ("cancel_entry", []) if self.entry == "working" => {
                self.entry = "canceling";
            }

            ("entry_done", &[n]) if self.entry == "canceling" && n == 100 - self.bought => {
                self.entry = "done";
            }

            ("bid", &[seq, ms, px, sync])
                if seq > self.sequence
                    && ms > 0
                    && ms >= self.observed
                    && ms <= t
                    && px > 0
                    && sync <= 1 =>
            {
                self.sequence = seq;
                self.observed = ms;
            }

            ("clock", []) => (),

            ("linked" | "stop" | "reduce", &[g, n])
                if self.phase == "none"
                    && g == self.generation + 1
                    && n > 0
                    && n <= self.open() =>
            {
                self.group = match op {
                    "linked" if self.taken < 10 => "linked",
                    "stop" => "stop",
                    "reduce" => "reduce",
                    _ => return Err("target spent"),
                };

                self.generation = g;
                self.phase = "pending";
                self.held = n;
            }

            (_, [g, tail @ ..]) if self.phase != "none" && *g == self.generation => {
                self.protected = 0;

                match (op, tail) {
                    ("ack" | "reconfirm", &[n])
                        if n <= self.held
                            && self.held > 0
                            && (n == 0 || self.group != "reduce")
                            && matches!(
                                (op, self.phase),
                                ("ack", "pending") | ("reconfirm", "unknown")
                            ) =>
                    {
                        self.phase = "working";
                        self.protected = n;
                    }

                    ("cancel", []) if self.phase == "working" => {
                        self.phase = "canceling";
                    }

                    ("lost", []) => {
                        self.phase = "unknown";
                    }

                    ("clear", []) => {
                        self.phase = "none";
                        self.group = "none";
                        self.held = 0;
                    }

                    ("take" | "stopped" | "reduced", &[n]) if n > 0 && n <= self.held => {
                        match (op, self.group) {
                            ("take", "linked") if n <= 10 - self.taken => {
                                self.taken += n;
                            }

                            ("stopped", "stop" | "linked") | ("reduced", "reduce") => (),

                            _ => return Err("fill kind"),
                        }

                        self.held -= n;
                        self.sold += n;
                        self.phase = "unknown";
                    }

                    _ => return Err("report"),
                }
            }

            _ => return Err("event"),
        }

        if self.protected > self.held || self.held > self.open() {
            return Err("budget");
        }

        if self.short() == 0 {
            self.since = 0;
        } else if self.since == 0 {
            self.since = t;
        }

        Ok(self)
    }

    pub fn compare(self, v: &Value) -> R<()> {
        let x = &v["inventory"];

        let want = x["desired_sale"].as_u64().ok_or("desired")?;

        if want > self.open()
            || *x
                != json!({
                    "bought": self.bought,
                    "sold": self.sold,
                    "open": self.open(),
                    "reserved": self.held,
                    "unreserved": self.open() - self.held,
                    "protected": self.protected,
                    "shortfall": self.short(),
                    "desired_sale": want,
                    "desired_remaining": self.open() - want
                })
        {
            return Err("inventory");
        }

        if v["event_id"] != self.id
            || v["now_ms"] != self.now
            || v["entry_state"] != self.entry
            || v["phase"] != self.phase
            || v["group"] != self.group
            || v["generation"] != self.generation
            || v["closed"] != self.closed()
            || v["feed_sequence"] != self.sequence
        {
            return Err("lifecycle");
        }

        if v["gap_ms"] != self.elapsed
            || v["gap_since_ms"] != self.since
            || v["breached"] != self.breached
            || v["freeze"] != self.guard().blocks_increase()
        {
            return Err("protection");
        }

        Ok(())
    }

    pub fn row(self) -> String {
        let pending = if self.entry == "done" {
            0
        } else {
            100 - self.bought
        };

        format!(
            "{},{},{},{},{},{},{},{},{},{},{:?},{},false",
            self.id,
            self.open(),
            self.held,
            self.protected,
            self.short(),
            pending,
            self.open() + pending,
            self.elapsed,
            self.breached,
            self.closed(),
            self.guard(),
            self.guard().blocks_increase()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_and_cancel_race() {
        let a = Book::start()
            .next("1 1704067200000 buy 40")
            .unwrap()
            .next("2 1704067200001 stop 1 40")
            .unwrap();

        assert_eq!(
            a.next("3 1704067200009 ack 1 40").unwrap().guard(),
            Guard::Review
        );

        assert_eq!(
            a.next("3 1704067200010 ack 1 40").unwrap().guard(),
            Guard::Breach
        );

        let b = a
            .next("3 1704067200002 ack 1 40")
            .unwrap()
            .next("4 1704067200003 cancel_entry")
            .unwrap()
            .next("5 1704067200004 buy 7")
            .unwrap();

        assert_eq!(
            (b.open(), b.held, b.short(), b.guard()),
            (47, 40, 7, Guard::Gap)
        );

        for cmd in [
            "5 1704067200004 buy 7",
            "6 1704067200005 entry_done 60",
            "7 1704067200006 clear 2",
            "8 1704067200007 stopped 1 41",
            "9 1704067200008 stop 2 7",
        ] {
            assert!(b.next(cmd).is_err());
        }
    }
}
