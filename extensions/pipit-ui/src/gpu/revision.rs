// A frame may be submitted twice, skipped, or sent to a different device.
// An address or a document version alone isn't a valid GPU cache key.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Revision {
    source: u64,
    serial: u64,
}

impl Revision {
    pub fn new(source: u64) -> Self {
        Self { source, serial: 0 }
    }

    pub fn advance(&mut self) {
        self.serial += 1;
    }
}
