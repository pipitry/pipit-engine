//! 播放器与存档共享的序列化结构，不依赖 Bevy、GPU 或 特定动画运行时许可条款。

/// 烘焙后仍保留精确时间的业务事件，不按采样帧率量化。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AnimationEvent {
    pub time: f32,
    pub name: String,
    pub int_value: i32,
    pub float_value: f32,
    pub string_value: Option<String>,
    pub audio: Option<EventAudio>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EventAudio {
    pub path: String,
    pub volume: f32,
    pub balance: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PlayMode {
    Once,
    Loop,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PlaybackEvent {
    Started {
        animation: String,
    },
    Completed {
        animation: String,
        looping: bool,
    },
    Event {
        animation: String,
        event: AnimationEvent,
    },
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlaybackSnapshotData {
    pub animation: String,
    pub time: f32,
    pub mode: PlayMode,
    pub completed: bool,
    pub queue: Vec<(String, PlayMode)>,
    pub pending: Vec<PlaybackEvent>,
    pub speed: f32,
    pub paused: bool,
    pub skins: Vec<String>,
    pub hidden: Vec<String>,
    pub attachments: Vec<(String, Option<String>)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_snapshot_round_trips_json() {
        let snapshot = PlaybackSnapshotData {
            animation: "walk".into(),
            time: 0.375,
            mode: PlayMode::Loop,
            completed: false,
            queue: vec![("attack".into(), PlayMode::Once)],
            pending: vec![
                PlaybackEvent::Started {
                    animation: "walk".into(),
                },
                PlaybackEvent::Event {
                    animation: "attack".into(),
                    event: AnimationEvent {
                        time: 0.25,
                        name: "strike".into(),
                        int_value: 2,
                        float_value: 0.5,
                        string_value: Some("heavy".into()),
                        audio: Some(EventAudio {
                            path: "sfx/hit.ogg".into(),
                            volume: 0.8,
                            balance: -0.1,
                        }),
                    },
                },
            ],
            speed: 1.25,
            paused: false,
            skins: vec!["default".into(), "armor".into()],
            hidden: vec!["helmet".into()],
            attachments: vec![("weapon".into(), Some("sword".into()))],
        };
        let json = serde_json::to_string(&snapshot).unwrap();
        let decoded: PlaybackSnapshotData = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, snapshot);
    }
}
