//! Transport-independent ownership and presentation transitions.
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submission {
    pub session: u32,
    pub surface: u32,
    pub buffer: u32,
    pub serial: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Presented,
    Headless,
    Dropped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    BufferRelease(Submission),
    FrameDone(Submission, Outcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    Unknown,
    Busy,
    Limit,
    Duplicate,
}

struct Pending {
    key: Submission,
    released: bool,
    done: bool,
}

/// One instance per connection. Dropping it cancels all outstanding records.
pub struct Timeline {
    session: u32,
    max_buffers: usize,
    max_pending: usize,
    free_bytes: u64,
    buffers: BTreeMap<u32, u64>,
    pending: BTreeMap<u64, Pending>,
    last: u64,
}

impl Timeline {
    pub fn new(session: u32, max_buffers: usize, max_pending: usize, bytes: u64) -> Self {
        Self {
            session,
            max_buffers,
            max_pending,
            free_bytes: bytes,
            buffers: BTreeMap::new(),
            pending: BTreeMap::new(),
            last: 0,
        }
    }

    /// Charge the validated storage size, including stride padding.
    pub fn register(&mut self, id: u32, bytes: u64) -> Result<(), Error> {
        if id == 0 || bytes == 0 {
            return Err(Error::Invalid);
        }
        if self.buffers.contains_key(&id) {
            return Err(Error::Duplicate);
        }
        if self.buffers.len() >= self.max_buffers || bytes > self.free_bytes {
            return Err(Error::Limit);
        }
        self.buffers.insert(id, bytes);
        self.free_bytes -= bytes;
        Ok(())
    }

    fn busy(&self, buffer: u32) -> bool {
        self.pending
            .values()
            .any(|p| p.key.buffer == buffer && !p.released)
    }

    pub fn destroy(&mut self, id: u32) -> Result<(), Error> {
        if self.busy(id) {
            return Err(Error::Busy);
        }
        self.free_bytes += self.buffers.remove(&id).ok_or(Error::Unknown)?;
        Ok(())
    }

    /// The caller validates surface ownership and storage readiness first.
    pub fn validate(&self, key: Submission) -> Result<(), Error> {
        if key.session != self.session || key.surface == 0 || key.serial <= self.last {
            return Err(Error::Invalid);
        }
        if !self.buffers.contains_key(&key.buffer) {
            return Err(Error::Unknown);
        }
        if self.busy(key.buffer) {
            return Err(Error::Busy);
        }
        if self.pending.len() >= self.max_pending {
            return Err(Error::Limit);
        }
        Ok(())
    }

    pub fn submit(&mut self, key: Submission) -> Result<(), Error> {
        self.validate(key)?;
        self.pending.insert(
            key.serial,
            Pending {
                key,
                released: false,
                done: false,
            },
        );
        self.last = key.serial;
        Ok(())
    }

    /// Validate one transition before delivering its notification.
    pub fn notify(&mut self, event: Event) -> Result<(), Error> {
        let key = match event {
            Event::BufferRelease(k) | Event::FrameDone(k, _) => k,
        };
        let p = self
            .pending
            .get_mut(&key.serial)
            .filter(|p| p.key == key)
            .ok_or(Error::Unknown)?;
        let flag = match event {
            Event::BufferRelease(_) => &mut p.released,
            Event::FrameDone(_, _) => &mut p.done,
        };
        if *flag {
            return Err(Error::Duplicate);
        }
        *flag = true;
        if p.released && p.done {
            self.pending.remove(&key.serial);
        }
        Ok(())
    }

    /// A new admission limit never evicts previously accepted work.
    pub fn set_depth(&mut self, depth: usize) -> bool {
        if depth == 0 || !self.pending.is_empty() {
            return false;
        }
        self.max_pending = depth;
        true
    }

    pub fn in_flight(&self) -> usize {
        self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::{Event::*, Outcome::*, *};

    const A: Submission = Submission {
        session: 7,
        surface: 1,
        buffer: 4,
        serial: 1,
    };
    const B: Submission = Submission { serial: 2, ..A };

    #[test]
    fn early_release_and_late_completion_cannot_unlock_a_new_frame() {
        let mut t = Timeline::new(7, 1, 2, 64);
        t.register(4, 64).unwrap();
        t.submit(A).unwrap();
        t.notify(BufferRelease(A)).unwrap();
        t.destroy(4).unwrap();
        t.register(4, 64).unwrap();
        t.submit(B).unwrap();
        assert_eq!(t.notify(BufferRelease(A)), Err(Error::Duplicate));
        t.notify(FrameDone(A, Presented)).unwrap();
        assert_eq!(t.destroy(4), Err(Error::Busy));
        assert_eq!(t.notify(BufferRelease(A)), Err(Error::Unknown));
        t.notify(FrameDone(B, Dropped)).unwrap();
        assert_eq!(t.destroy(4), Err(Error::Busy));
        t.notify(BufferRelease(B)).unwrap();
        t.destroy(4).unwrap();
        assert_eq!(t.in_flight(), 0);
    }

    #[test]
    fn all_outcomes_and_both_orders() {
        for outcome in [Presented, Dropped, Headless] {
            for first_release in [true, false] {
                let mut t = Timeline::new(7, 1, 1, 4);
                t.register(4, 4).unwrap();
                t.submit(A).unwrap();
                let mut events = [BufferRelease(A), FrameDone(A, outcome)];
                if !first_release {
                    events.reverse();
                }
                t.notify(events[0]).unwrap();
                assert_eq!(t.notify(events[0]), Err(Error::Duplicate));
                assert_eq!(t.in_flight(), 1);
                assert_eq!(
                    t.submit(B),
                    Err(if first_release {
                        Error::Limit
                    } else {
                        Error::Busy
                    })
                );
                t.notify(events[1]).unwrap();
                assert_eq!(t.submit(A), Err(Error::Invalid));
                t.submit(B).unwrap();
            }
        }
    }

    #[test]
    fn quota_and_rejected_submissions_are_atomic() {
        let mut t = Timeline::new(7, 2, 1, 16);
        assert_eq!(t.register(4, 0), Err(Error::Invalid));
        assert_eq!(t.submit(A), Err(Error::Unknown));
        t.register(4, 8).unwrap();
        assert_eq!(t.register(4, 8), Err(Error::Duplicate));
        assert_eq!(t.register(5, u64::MAX), Err(Error::Limit));
        t.register(5, 4).unwrap();
        assert_eq!(t.register(6, 1), Err(Error::Limit));
        t.submit(A).unwrap();
        assert_eq!(t.submit(Submission { buffer: 5, ..B }), Err(Error::Limit));
        t.destroy(5).unwrap();
        t.register(6, 8).unwrap();
    }

    #[test]
    fn disconnect_and_delayed_foreign_feedback() {
        let mut t = Timeline::new(7, 1, 1, 4);
        t.register(4, 4).unwrap();
        t.submit(A).unwrap();
        drop(t);
        let mut next = Timeline::new(8, 1, 1, 4);
        let new = Submission { session: 8, ..A };
        assert_eq!(next.submit(new), Err(Error::Unknown));
        next.register(4, 4).unwrap();
        assert_eq!(next.submit(A), Err(Error::Invalid));
        next.submit(new).unwrap();
        assert_eq!(next.notify(BufferRelease(A)), Err(Error::Unknown));
        assert_eq!(
            next.notify(BufferRelease(Submission { surface: 9, ..new })),
            Err(Error::Unknown)
        );
        assert_eq!(next.destroy(4), Err(Error::Busy));
    }
}
