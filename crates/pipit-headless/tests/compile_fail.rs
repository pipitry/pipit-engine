#[test]
fn reject_invalid_ownership() {
    let tests = trybuild::TestCases::new();
    tests.compile_fail("tests/ui/escaped_world.rs");
    tests.compile_fail("tests/ui/moved_world.rs");
}
