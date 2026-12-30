use pipit_ecs::{Schedule, ScheduleError, SystemError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Finish,
    Prepare,
    Simulate,
    Idle,
}

use Phase::*;

type Plan = Schedule<Phase, Vec<u8>, &'static str>;

fn record<const VALUE: u8>(log: &mut Vec<u8>) -> Result<(), &'static str> {
    log.push(VALUE);
    Ok(())
}

#[test]
fn phase_order_then_registration_order_is_stable_across_runs() {
    let mut plan = Plan::new([Prepare, Idle, Simulate, Finish]).unwrap();
    plan.add_system(Simulate, "first", record::<2>).unwrap();
    plan.add_system(Finish, "publish", record::<4>).unwrap();
    plan.add_system(Prepare, "first", record::<1>).unwrap();
    plan.add_system(Simulate, "second", record::<3>).unwrap();

    let mut log = Vec::new();
    plan.run(&mut log).unwrap();
    plan.run(&mut log).unwrap();
    assert_eq!(log, [1, 2, 3, 4, 1, 2, 3, 4]);
}

#[test]
fn rejected_registrations_do_not_change_the_plan() {
    assert!(matches!(Plan::new([]), Err(ScheduleError::Empty)));
    assert!(matches!(
        Plan::new([Prepare, Finish, Prepare]),
        Err(ScheduleError::DuplicatePhase(Prepare))
    ));

    let mut plan = Plan::new([Simulate]).unwrap();
    plan.add_system(Simulate, "only", record::<1>).unwrap();
    assert_eq!(
        plan.add_system(Idle, "only", |_| Err("unknown phase ran")),
        Err(ScheduleError::UnknownPhase(Idle))
    );
    assert_eq!(
        plan.add_system(Simulate, "only", |_| Err("duplicate ran")),
        Err(ScheduleError::DuplicateSystem(Simulate, "only"))
    );
    let mut log = Vec::new();
    plan.run(&mut log).unwrap();
    assert_eq!(log, [1]);
}

#[test]
fn first_error_stops_the_pass_keeps_writes_and_allows_a_fresh_pass() {
    let mut plan = Plan::new([Prepare, Simulate, Finish]).unwrap();
    plan.add_system(Prepare, "input", record::<1>).unwrap();
    plan.add_system(Simulate, "try", |log| {
        log.push(2);
        if log.len() == 2 {
            Err("not ready")
        } else {
            Ok(())
        }
    })
    .unwrap();
    plan.add_system(Simulate, "next", record::<3>).unwrap();
    plan.add_system(Finish, "last", record::<4>).unwrap();

    let mut log = Vec::new();
    let error = plan.run(&mut log).unwrap_err();
    assert_eq!(
        error,
        SystemError {
            phase: Simulate,
            system: "try",
            source: "not ready"
        }
    );
    assert_eq!(log, [1, 2]);
    plan.run(&mut log).unwrap();
    assert_eq!(log, [1, 2, 1, 2, 3, 4]);
}
