use super::*;
use Node::*;

type Task = Node<char, u8, u32>;

#[derive(Default)]
struct Trace(Vec<(char, u32)>);

impl Host<char, u32> for Trace {
    type Error = &'static str;

    fn test(&mut self, when: &u32, state: &State) -> Result<bool, Self::Error> {
        Ok(state.matches(Some(*when)))
    }

    fn action(&mut self, action: &char, state: &State, _: &mut Budget) -> Result<(), Self::Error> {
        if *action == '!' {
            return Err("host refused action");
        }
        self.0.push((*action, state.current()));
        Ok(())
    }
}

fn run(task: Task, ticks: &[u32]) -> Vec<(char, u32)> {
    let flow = Flow::new(1, task).unwrap();
    let mut runner = flow.start();
    let mut trace = Trace::default();
    for (i, elapsed) in ticks.iter().enumerate() {
        let status = runner
            .advance(*elapsed, None, &mut Budget::new(128), &mut trace)
            .unwrap();
        assert_eq!(status == Status::Finished, i + 1 == ticks.len());
    }
    trace.0
}

#[test]
fn dispatch_sees_prior_transitions_but_never_commits_false_guards() {
    let mut state = State::default();
    let mut seen = Vec::new();
    let rows = [
        ('a', Some(0), 1),
        ('b', Some(1), 99),
        ('a', Some(0), 2),
        ('a', None, 3),
        ('a', Some(1), 4),
    ];
    let mut budget = Budget::new(6);
    dispatch(
        &rows,
        &mut state,
        &mut budget,
        |&(event, from, to)| (event == 'a').then_some(Route { from, to: Some(to) }),
        |&(_, _, id), budget| {
            budget.spend()?;
            seen.push(id);
            Ok::<_, String>(id != 3)
        },
    )
    .unwrap();
    assert_eq!(seen, [1, 3, 4]);
    assert_eq!(state.current(), 4);
    assert!(budget.spend().is_err());
}

#[test]
fn dispatch_stops_before_failed_transition_and_next_row() {
    let mut state = State::default();
    let mut applied = Vec::new();
    for (limit, message) in [(1, "flow budget exhausted"), (3, "rejected")] {
        applied.clear();
        let result = dispatch(
            &[5, 7, 11],
            &mut state,
            &mut Budget::new(limit),
            |&to| {
                Some(Route {
                    from: None,
                    to: Some(to),
                })
            },
            |&id, _| {
                applied.push(id);
                if id == 7 { Err("rejected") } else { Ok(true) }
            },
        );
        assert_eq!(result, Err(message));
        assert_eq!(state.current(), 5);
        assert_eq!(applied.len(), if limit == 1 { 1 } else { 2 });
    }
}

#[test]
fn parallel_visits_deadlines_in_time_order_and_joins_at_latest() {
    let task = Sequence(vec![
        Parallel(vec![
            Sequence(vec![Wait(3), Action('b'), Transition(8)]),
            Repeat {
                times: 3,
                body: Box::new(Sequence(vec![Wait(1), Action('a')])),
            },
        ]),
        Wait(2),
        Action('c'),
    ]);
    let expected = [('a', 0), ('a', 0), ('b', 0), ('a', 8), ('c', 8)];
    for steps in [&[5][..], &[0, 1, 1, 1, 1, 1], &[2, 2, u32::MAX]] {
        assert_eq!(run(task.clone(), steps), expected);
    }
}

#[test]
fn restored_branch_is_not_retested_and_finished_lane_is_not_replayed() {
    let definition = r#"Parallel([
        Action('x'),
        Branch(when: 0, yes: Repeat(times: 2, body: Sequence([
            Transition(1), Wait(3), Action('y'),
        ])), no: Action('!')),
    ])"#;
    let root: Task = ron::from_str(definition).unwrap();
    let flow = Flow::new(3, root.clone()).unwrap();
    let mut runner = flow.start();
    let mut host = Trace::default();
    let mut budget = Budget::new(64);
    assert_eq!(
        runner.advance(4, None, &mut budget, &mut host),
        Ok(Status::Waiting)
    );
    let data = ron::to_string(runner.snapshot()).unwrap();
    let snapshot: Snapshot = ron::from_str(&data).unwrap();
    assert!(
        Flow::new(4, root)
            .unwrap()
            .restore(snapshot.clone())
            .is_err()
    );
    let mut resumed = flow.restore(snapshot).unwrap();
    assert_eq!(
        resumed.advance(2, None, &mut budget, &mut host),
        Ok(Status::Finished)
    );
    assert_eq!(host.0, [('x', 0), ('y', 1), ('y', 1)]);
    assert_eq!(
        resumed.advance(1, None, &mut Budget::new(0), &mut host),
        Ok(Status::Finished)
    );
}

#[test]
fn events_are_single_use_and_do_not_outlive_the_interval_start() {
    let flow = Flow::new(
        8,
        Parallel(vec![
            Sequence(vec![Wait(1), WaitEvent(9), Action('a')]),
            Sequence(vec![WaitEvent(9), Action('b')]),
            Sequence(vec![WaitEvent(9), Action('c')]),
        ]),
    )
    .unwrap();
    let mut host = Trace::default();
    let mut runner = flow.start();
    for (ticks, event, count) in [(1, 9, 1), (0, 4, 1), (0, 9, 2), (0, 9, 3)] {
        let status = runner
            .advance(ticks, Some(&event), &mut Budget::new(24), &mut host)
            .unwrap();
        assert_eq!(host.0.len(), count);
        assert_eq!(status == Status::Finished, count == 3);
    }
    assert_eq!(host.0, [('b', 0), ('a', 0), ('c', 0)]);
    let delayed = Flow::new(1, Task::Sequence(vec![Wait(1), WaitEvent(9)])).unwrap();
    let outcome = delayed
        .start()
        .advance(1, Some(&9), &mut Budget::new(8), &mut host);
    assert_eq!(outcome, Ok(Status::Waiting));
}

#[test]
fn finish_preempts_siblings_and_parent_continuation() {
    let task = Sequence(vec![
        Parallel(vec![
            Sequence(vec![Action('a'), Wait(u32::MAX), Action('!')]),
            Branch {
                when: 1,
                yes: Box::new(Action('!')),
                no: Box::new(Finish),
            },
            Action('!'),
        ]),
        Action('!'),
    ]);
    assert_eq!(run(task, &[u32::MAX]), [('a', 0)]);
}

#[test]
fn exhausted_repeat_and_host_failure_cannot_replay_partial_effects() {
    for (node, error, count) in [
        (
            Repeat {
                times: u32::MAX,
                body: Box::new(Task::Action('r')),
            },
            "flow budget exhausted",
            2,
        ),
        (
            Sequence(vec![Action('r'), Action('!')]),
            "host refused action",
            1,
        ),
    ] {
        let flow = Flow::new(0, node).unwrap();
        let mut runner = flow.start();
        let mut trace = Trace::default();
        let result = runner.advance(0, None, &mut Budget::new(3), &mut trace);
        assert_eq!(result, Err(error));
        assert!(flow.restore(runner.snapshot().clone()).is_err());
        assert!(
            runner
                .advance(0, None, &mut Budget::new(16), &mut trace)
                .is_err()
        );
        assert_eq!(trace.0.len(), count);
    }
}

#[test]
fn rejects_invalid_definitions_and_impossible_suspensions() {
    for bad in [
        Task::Wait(0),
        Sequence(vec![]),
        Parallel(vec![]),
        Repeat {
            times: 0,
            body: Box::new(Finish),
        },
        (0..32).fold(Finish, |node, _| Sequence(vec![node])),
        Parallel(vec![Wait(1); 4096]),
    ] {
        assert!(Flow::new(1, bad).is_err());
    }
    let flow = Flow::new(1, Task::Parallel(vec![Wait(5), WaitEvent(2)])).unwrap();
    for cursor in [
        "Lanes([Delay(6), Listening])",
        "Lanes([Delay(0), Done])",
        "Lanes([Done, Done])",
        "Lanes([Listening])",
        "At(1, Listening)",
    ] {
        let encoded = format!("(revision:1,state:0,cursor:{cursor})");
        let saved = ron::from_str(&encoded).unwrap();
        assert!(flow.restore(saved).is_err(), "{cursor}");
    }
}
