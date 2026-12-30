use super::*;

#[test]
fn wrong_start_position_is_invalid_even_with_correct_bytes() {
    check_position(std::convert::identity);
    check_position(DynSource::new);
}

fn check_position<S: PackSource>(wrap: impl FnOnce(Container) -> S) {
    let mut source = Container::new(0);
    source.mode = CursorMode::WrongPosition;
    let pack = AssetPack::open_with_source(wrap(source), PAK).unwrap();
    assert_eq!(
        pack.read("page/pixel.png").unwrap_err().kind(),
        ErrorKind::InvalidData
    );
}

#[test]
fn early_payload_eof_does_not_fill_cache() {
    check_eof(std::convert::identity);
    check_eof(DynSource::new);
}

fn check_eof<S: PackSource>(wrap: impl FnOnce(Container) -> S) {
    let source = Container::new(0);
    let trace = source.trace.clone();
    trace.eof_at.store(HEADER as usize + 5, Ordering::Relaxed);
    let assets = NativeAddressables::open_with_source(wrap(source), CATALOG).unwrap();
    assert_eq!(
        assets.read("pixel").unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
    assert_eq!(
        trace.reads.lock().unwrap()[2..],
        [(3, HEADER, 5), (3, HEADER + 5, 0)]
    );
    trace.eof_at.store(0, Ordering::Relaxed);
    assert_eq!(&*assets.read("pixel").unwrap(), PNG);
    assert_eq!(trace.reads.lock().unwrap()[4..], [(4, HEADER, PNG.len())]);
}

#[test]
fn short_reads_reassemble_header_index_and_payload() {
    check_short_reads(std::convert::identity);
    check_short_reads(DynSource::new);
}

fn check_short_reads<S: PackSource>(wrap: impl FnOnce(Container) -> S) {
    let mut source = Container::new(0);
    source.mode = CursorMode::ShortReads;
    let assets = NativeAddressables::open_with_source(wrap(source), CATALOG).unwrap();
    assert_eq!(&*assets.read("texture").unwrap(), BASIS);
}
