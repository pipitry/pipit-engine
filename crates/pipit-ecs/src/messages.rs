use crate::World;
use std::marker::PhantomData;

/// Two host frames of one message type. Sequences start at zero and are
/// never reset, even when both buffers are cleared.
pub struct Messages<T> {
    previous: Vec<T>,
    current: Vec<T>,
    next_seq: u64,
}

impl<T> Default for Messages<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Messages<T> {
    /// Empty stream.
    pub fn new() -> Self {
        Self::with_capacity(0)
    }

    /// Preallocate each frame independently.
    pub fn with_capacity(per_frame: usize) -> Self {
        Self {
            previous: Vec::with_capacity(per_frame),
            current: Vec::with_capacity(per_frame),
            next_seq: 0,
        }
    }

    /// Sequence number of the next message.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Number of retained messages across both frames.
    pub fn len(&self) -> usize {
        self.previous.len() + self.current.len()
    }

    /// Whether both frames are empty.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Messages sent since the last rotation, independent of all reader positions.
    pub fn current(&self) -> &[T] {
        &self.current
    }

    /// Visit only the current frame in send order, without consuming messages.
    pub fn iter_current(&self) -> std::slice::Iter<'_, T> {
        self.current().iter()
    }

    /// Append and return the assigned sequence. Panics before sequence wrap.
    pub fn send(&mut self, value: T) -> u64 {
        let seq = self.next_seq;
        let next = seq.checked_add(1).expect("message sequence exhausted");
        self.current.push(value);
        self.next_seq = next;
        seq
    }

    /// Discard the older frame and rotate, keeping both capacities.
    pub fn update(&mut self) {
        self.previous.clear();
        std::mem::swap(&mut self.previous, &mut self.current);
    }

    /// Discard retained values without rewinding any sequence numbers.
    pub fn clear_preserving_cursors(&mut self) {
        self.previous.clear();
        self.current.clear();
    }

    /// Drain both frames in send order, retaining capacity and the next sequence.
    /// Dropping the iterator discards its remainder. Even lagging readers will
    /// resume at the first subsequent send, not at a reused sequence.
    pub fn drain_preserving_cursors(&mut self) -> impl Iterator<Item = T> + '_ {
        self.previous.drain(..).chain(self.current.drain(..))
    }
}

/// One reader's position in one stream. Use a separate cursor per consumer.
pub struct MessageCursor<T> {
    next: u64,
    marker: PhantomData<fn(T) -> T>,
}

impl<T> Default for MessageCursor<T> {
    fn default() -> Self {
        Self {
            next: 0,
            marker: PhantomData,
        }
    }
}

impl<T> MessageCursor<T> {
    /// Start at the oldest retained message on the first read.
    pub fn new() -> Self {
        Self::default()
    }

    /// First sequence not yet consumed, before accounting for expired frames.
    pub fn next_seq(&self) -> u64 {
        self.next
    }

    /// Skip all messages sent so far for this reader alone.
    pub fn clear(&mut self, messages: &Messages<T>) {
        self.next = self.next.max(messages.next_seq);
    }

    /// Whether this reader has no unread retained messages. Does not advance it.
    pub fn is_empty(&self, messages: &Messages<T>) -> bool {
        messages.is_empty() || self.next >= messages.next_seq
    }

    /// Skip expired sequences, then consume in send order. Dropping a partially
    /// consumed iterator leaves the unvisited suffix for the next read.
    pub fn read<'m>(&mut self, messages: &'m Messages<T>) -> impl Iterator<Item = &'m T> {
        let oldest = messages.next_seq - messages.len() as u64;
        self.next = self.next.max(oldest);
        let offset = (self.next.min(messages.next_seq) - oldest) as usize;
        let split = messages.previous.len();
        messages.previous[offset.min(split)..]
            .iter()
            .chain(&messages.current[offset.saturating_sub(split)..])
            .inspect(move |_| self.next += 1)
    }
}

impl World {
    fn stream<T: 'static>(&mut self) -> &mut Messages<T> {
        self.streams
            .ensure::<Messages<T>>(|data| {
                data.downcast_mut::<Messages<T>>()
                    .expect("message stream")
                    .update();
            })
            .1
    }

    /// Create a stream if absent. Re-registration never discards data.
    pub fn register_messages<T: 'static>(&mut self) {
        self.stream::<T>();
    }

    /// Append to a lazily registered stream, returning the assigned sequence.
    pub fn send_message<T: 'static>(&mut self, value: T) -> u64 {
        self.stream().send(value)
    }

    /// Append a batch in iterator order.
    pub fn extend_messages<T: 'static>(&mut self, values: impl IntoIterator<Item = T>) {
        let stream = self.stream::<T>();
        for value in values {
            stream.send(value);
        }
    }

    /// Shared read access without implicit registration or consumption.
    pub fn messages<T: 'static>(&self) -> Option<&Messages<T>> {
        self.streams.get()
    }

    /// Borrow a registered stream exclusively. Never creates a missing stream.
    pub fn messages_mut_existing<T: 'static>(&mut self) -> Option<&mut Messages<T>> {
        self.streams.get_mut()
    }

    /// Explicit host frame boundary; never called by change ticks or commands.
    pub fn update_all_messages(&mut self) {
        for stream in self.streams.slots() {
            (stream.op)(stream.data.as_mut());
        }
    }

    /// Rotate every stream once. Alias for [`Self::update_all_messages`].
    pub fn update_messages(&mut self) {
        self.update_all_messages();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn sequence_exhaustion_never_rewinds_or_appends() {
        let mut messages = Messages {
            next_seq: u64::MAX - 1,
            ..Messages::new()
        };
        assert_eq!(messages.send(42), u64::MAX - 1);
        messages.update();
        let result = catch_unwind(AssertUnwindSafe(|| messages.send(43)));
        assert!(result.is_err());
        let mut reader = MessageCursor::new();
        assert!(reader.read(&messages).copied().eq([42]));
        assert_eq!(reader.next_seq(), u64::MAX);
        messages.clear_preserving_cursors();
        assert_eq!(messages.next_seq(), u64::MAX);
    }
}
