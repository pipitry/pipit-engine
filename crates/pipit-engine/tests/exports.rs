//! Check type identity through consumer-facing paths, not just feature resolution.
use std::any::TypeId;

fn same<A: 'static, B: 'static>() {
    assert_eq!(TypeId::of::<A>(), TypeId::of::<B>());
}

#[test]
fn headless_by_default() {
    same::<pipit_engine::prelude::WakePolicy, pipit_headless::WakePolicy>();
}

#[cfg(feature = "gpu")]
#[test]
fn graphics_exports() {
    same::<pipit_engine::gpu::DeviceId, pipit_gpu::DeviceId>();
    #[cfg(feature = "full")]
    same::<pipit_engine::full::gpu::Error, pipit_gpu::Error>();
    #[cfg(feature = "wgpu")]
    same::<pipit_engine::wgpu::GraphicsDevice, pipit_wgpu::GraphicsDevice>();
    #[cfg(all(feature = "wgpu", feature = "full"))]
    same::<pipit_engine::full::wgpu::GraphicsDevice, pipit_wgpu::GraphicsDevice>();
    #[cfg(feature = "ui")]
    same::<pipit_engine::ui::gpu::Transfers, pipit_ui::gpu::Transfers>();
    #[cfg(feature = "particles")]
    same::<pipit_engine::particles::gpu::View, pipit_particles::gpu::View>();
}

#[cfg(feature = "full-core")]
#[test]
fn core_exports() {
    use pipit_engine::{ecs, flow, full, playback, pshd, window};
    same::<ecs::World, full::ecs::World>();
    same::<flow::State, pipit_flow::State>();
    same::<playback::PlayMode, pipit_playback::PlayMode>();
    same::<pshd::Stage, full::pshd::Stage>();
    same::<window::UpdateMode, pipit_window::UpdateMode>();
}

#[cfg(feature = "full-extensions")]
#[test]
fn official_exports() {
    use pipit_engine::{addressables, audio, r#mod, particles, physics, quickjs, save, ui};
    same::<ui::UiInstance, pipit_ui::UiInstance>();
    same::<audio::Volume, pipit_audio::Volume>();
    same::<physics::Vec2, pipit_physics::Vec2>();
    same::<particles::ParticleClockId, pipit_particles::ParticleClockId>();
    same::<save::save_protocol::StateBudget, pipit_save::save_protocol::StateBudget>();
    same::<addressables::FsSource, pipit_addressables::FsSource>();
    same::<quickjs::JsError, pipit_quickjs::JsError>();
    same::<r#mod::ModError, pipit_mod::ModError>();
}
