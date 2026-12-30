use super::*;
use stateright::{Checker, Model, Property};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FrameEvent {
    Normal,
    Screenshot,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GateTrace {
    gate: StaticCameraGate,
    was_asleep: bool,
    last_event: Option<FrameEvent>,
    last_active: bool,
}

struct StaticCameraModel {
    initial: u8,
}

impl Model for StaticCameraModel {
    type State = GateTrace;
    type Action = FrameEvent;

    fn init_states(&self) -> Vec<Self::State> {
        vec![GateTrace {
            gate: StaticCameraGate::new(self.initial),
            was_asleep: self.initial == 0,
            last_event: None,
            last_active: false,
        }]
    }

    fn actions(&self, _: &Self::State, actions: &mut Vec<FrameEvent>) {
        actions.push(FrameEvent::Normal);
        actions.push(FrameEvent::Screenshot);
    }

    fn next_state(&self, state: &Self::State, action: FrameEvent) -> Option<Self::State> {
        let mut gate = state.gate;
        let was_asleep = gate.remaining() == 0;
        let active = gate.step(action == FrameEvent::Screenshot);
        Some(GateTrace {
            gate,
            was_asleep,
            last_event: Some(action),
            last_active: active,
        })
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            Property::<Self>::always("screenshot always wakes static offscreen camera", |_, s| {
                s.last_event != Some(FrameEvent::Screenshot) || s.last_active
            }),
            Property::<Self>::always("slept camera stays asleep on normal frames", |_, s| {
                !(s.last_event == Some(FrameEvent::Normal) && s.was_asleep && s.last_active)
            }),
            Property::<Self>::always("remaining frames never exceed initial budget", |m, s| {
                s.gate.remaining() <= m.initial
            }),
        ]
    }
}

#[test]
fn model_check_static_camera_gate() {
    for initial in 0..=4 {
        let check = StaticCameraModel { initial }
            .checker()
            .threads(1)
            .spawn_bfs()
            .join();
        check.assert_properties();
        assert!(check.unique_state_count() <= (initial as usize + 1) * 6);
    }
}

#[test]
fn fade_alpha_bucket_matches_drop_contract_and_handles_edges() {
    assert_eq!(fade_alpha_bucket(0.0, 2.2, 0.45), 255);
    assert_eq!(fade_alpha_bucket(1.75, 2.2, 0.45), 255);
    let mid = fade_alpha_bucket(1.8, 2.2, 0.45);
    assert!(mid > 0 && mid < 255);
    assert_eq!(fade_alpha_bucket(2.2, 2.2, 0.45), 0);
    assert_eq!(fade_alpha_bucket(f32::NAN, 2.2, 0.45), 0);
    assert_eq!(fade_alpha_bucket(1.0, 2.2, 0.0), 0);
}
