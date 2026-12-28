use super::{Action, Error as E, Event, Opening, Record, View};

fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_graphic())
}

/// The only mutable owner. Each successful transition appends one record.
#[derive(Debug)]
pub struct Book {
    opening: Opening,
    initial: View,
    records: Vec<Record>,
    capacity: usize,
}

impl Book {
    /// Capacity limits distinct packages. A terminal action always has room.
    pub fn open(opening: Opening, capacity: usize) -> Result<Self, E> {
        if capacity == 0 {
            return Err(E::Capacity);
        }
        Ok(Self {
            initial: opening.initial()?,
            opening,
            records: Vec::new(),
            capacity,
        })
    }

    pub fn view(&self) -> &View {
        self.records.last().map_or(&self.initial, |r| &r.after)
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// Exact duplicates return the historical receipt. Current funds are in view().
    pub fn apply(&mut self, event: Event) -> Result<&Record, E> {
        if event.action == Action::ReconcilePaper
            || self
                .records
                .last()
                .is_some_and(|r| r.event.action == Action::ReconcilePaper)
        {
            return Err(E::Conflict);
        }
        let index = usize::try_from(event.sequence)
            .map_err(|_| E::Overflow)?
            .checked_sub(1)
            .ok_or(E::Version)?;
        if index < self.records.len() {
            let old = &self.records[index];
            return if old.event == event {
                Ok(old)
            } else {
                Err(E::Conflict)
            };
        }
        if index != self.records.len() {
            return Err(E::Version);
        }
        let current = self.view();
        if event.at < current.at {
            return Err(E::Time);
        }
        let p = &event.package;
        if !valid(&p.id) {
            return Err(E::Identity);
        }

        // All fallible work targets a private candidate.
        let mut next = current.clone();
        next.sequence = event.sequence;
        next.at = event.at;
        match &event.action {
            Action::Reserve => {
                if current.active.is_some() {
                    return Err(E::Active);
                }
                if self.records.iter().any(|r| r.event.package.id == p.id) {
                    return Err(E::Duplicate);
                }
                // On entry to idle, every prior package has exactly two records.
                if self.records.len() / 2 >= self.capacity {
                    return Err(E::Capacity);
                }
                self.opening.reserve(p, &mut next)?;
            }
            action => {
                let hold = next.active.as_mut().ok_or(E::Conflict)?;
                if &hold.package != p {
                    return Err(E::Conflict);
                }
                if hold.frozen {
                    return Err(E::Frozen);
                }
                if let Action::ReleaseUnsent(proof) = action {
                    if !valid(proof) {
                        return Err(E::Identity);
                    }
                    if self.records.iter().any(|r| &r.event.action == action) {
                        return Err(E::Duplicate);
                    }
                    // No fills or cash flows can be posted in this model.
                    next = View {
                        sequence: event.sequence,
                        at: event.at,
                        ..self.initial.clone()
                    };
                } else {
                    hold.frozen = true;
                }
            }
        }
        self.records.push(Record { event, after: next });
        Ok(&self.records[index])
    }

    /// Rebuild from independently retained commands and compare every receipt.
    /// The caller must supply the trusted opening and the complete command stream.
    pub fn replay(
        opening: Opening,
        capacity: usize,
        commands: &[Event],
        records: &[Record],
    ) -> Result<Self, E> {
        if commands.len() != records.len() {
            return Err(E::Replay);
        }
        let mut book = Self::open(opening, capacity)?;
        for (command, row) in commands.iter().zip(records) {
            if command != &row.event
                || command.sequence != book.view().sequence.checked_add(1).ok_or(E::Overflow)?
                || book.apply(command.clone())? != row
            {
                return Err(E::Replay);
            }
        }
        Ok(book)
    }
}

#[cfg(unix)]
impl Book {
    // One final record. A new package requires a newly reconciled opening.
    pub(crate) fn close_pair(
        &mut self,
        at: u64,
        empty: bool,
        cash: u128,
        lots: u64,
    ) -> Result<Record, E> {
        let mut v = self.view().clone();
        let h = v.active.as_mut().ok_or(E::Conflict)?;
        if h.frozen || at < v.at || cash > h.purchase_atoms || lots > h.sell_lots {
            return Err(E::Conflict);
        }
        let package = h.package.clone();
        let sequence = v.sequence.checked_add(1).ok_or(E::Overflow)?;
        if empty {
            v = self.initial.clone();
        } else {
            h.frozen = true;
            h.purchase_atoms -= cash;
            h.sell_lots -= lots;
            v.cash_free_atoms = v.cash_free_atoms.checked_add(cash).ok_or(E::Overflow)?;
            let free = v.free_lots.get_mut(&package.change.asset).ok_or(E::Scope)?;
            *free = free.checked_add(lots).ok_or(E::Overflow)?;
        }
        v.sequence = sequence;
        v.at = at;
        let event = Event {
            package,
            sequence,
            at,
            action: Action::ReconcilePaper,
        };
        let row = Record { event, after: v };
        self.records.push(row.clone());
        Ok(row)
    }
}
