# pipit-playback

Pipit 的纯数据动画播放快照与事件契约层。仅依赖 `serde`，零 Bevy、零 GPU、零 特定动画运行时许可耦合，供无头存档层与独立动画插件共享序列化结构。

## 导出类型

- `AnimationEvent`、`EventAudio`：保留精确事件时间戳与音频元数据的动画业务事件。
- `PlayMode`：`Once` / `Loop` 播放模式。
- `PlaybackEvent`：`Started`、`Completed`、`Event` 播放生命周期消息。
- `PlaybackSnapshotData`：当前动画、时间、队列、待发事件、速度、暂停态、叠加皮肤、隐藏槽位与附件覆盖的完整可序列化快照。

## 验证

```sh
cargo test --locked -p pipit-playback
cargo tree --locked -p pipit-playback --edges normal
```

## License

Licensed under [MITNC-1.0](LICENSE).
