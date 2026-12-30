//! An encoding reservation is single-use. Fence serials are device-local and
//! may also advance for uploads or presents, so they are not reservations.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmissionId {
    owner: u64,
    serial: u64,
}
impl SubmissionId {
    pub fn same_queue(self, other: Self) -> bool {
        self.owner == other.owner
    }
}
#[derive(Debug)]
pub struct SubmissionToken(SubmissionId);
impl SubmissionToken {
    pub fn id(&self) -> SubmissionId {
        self.0
    }
}
pub trait ReserveSubmission {
    fn reserve(&mut self) -> Option<SubmissionToken>;
}

/// One per backend queue, not per frame or view. The SDL queue is private
/// to its submitter: tokens cannot be completed by another backend.
pub struct SubmissionQueue {
    pub(super) owner: u64,
    issued: u64,
    consumed: u64,
}
impl ReserveSubmission for SubmissionQueue {
    fn reserve(&mut self) -> Option<SubmissionToken> {
        self.issued = self.issued.checked_add(1)?;
        Some(SubmissionToken(SubmissionId {
            owner: self.owner,
            serial: self.issued,
        }))
    }
}
impl SubmissionQueue {
    pub fn new() -> Option<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let owner = NEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .ok()?;
        Some(Self {
            owner,
            issued: 0,
            consumed: 0,
        })
    }
    pub(super) fn claim(&mut self, token: SubmissionToken) -> Option<SubmissionId> {
        let id = token.id();
        if id.owner != self.owner || id.serial <= self.consumed {
            return None;
        }
        self.consumed = id.serial;
        Some(id)
    }
    /// The synchronous backend has already executed each returned receipt.
    /// A queue can acknowledge only its own submissions, never an SDL fence.
    pub fn poll(&self, receipt: &mut RenderReceipt) -> bool {
        if receipt.owner != self.owner
            || receipt.submission == 0
            || receipt.submission > self.consumed
        {
            return false;
        }
        receipt.gpu_completed = true;
        true
    }
    /// Adapter for a synchronous, non-SDL command backend. The backend must
    /// accept the entire view or fail; no previous receipt can be re-stamped.
    pub fn submit(
        &mut self,
        token: SubmissionToken,
        commands: &[FrameCommand<'_>],
        execute: impl FnOnce(&[FrameCommand<'_>]) -> Result<(), String>,
    ) -> Result<RenderReceipt, String> {
        let id = self.claim(token).ok_or("foreign or stale reservation")?;
        let [FrameCommand::Begin(view), draws @ .., FrameCommand::Resolve] = commands else {
            return Err("expected one complete view".into());
        };
        let mut r = RenderReceipt {
            owner: self.owner,
            submission: id.serial,
            ..Default::default()
        };
        for &draw in draws {
            match draw {
                FrameCommand::Custom {
                    material,
                    vertices,
                    instances,
                } if vertices >= 3 && material.shader != 0 => {
                    r.record_draw(material.shader, instances)
                }
                FrameCommand::Mesh(mesh) if mesh.material.shader != 0 => {
                    let n = match mesh.mirror {
                        Indices::U16(v) => v.len(),
                        Indices::U32(v) => v.len(),
                    };
                    if n < 3 {
                        return Err("empty mesh".into());
                    }
                    r.record_draw(mesh.material.shader, mesh.instances);
                }
                FrameCommand::Quads { scene, .. } if scene.camera == view.camera => {
                    for b in scene.batches {
                        r.record_draw(0, b.count);
                    }
                }
                _ => return Err("invalid view draw".into()),
            }
        }
        execute(commands)?;
        r.submitted = true;
        r.view_submitted = true;
        r.camera_id = Some(view.camera_id);
        r.bind_view(id, *view);
        Ok(r)
    }
}
/// Observe up to sixteen distinct shaders. Overflow discards evidence, never
/// creates it. Normal rendering does not depend on the coverage capacity.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Evidence {
    view: Option<(SubmissionId, View)>,
    objects: u64,
    // (first drawn key, queue-local canonical program key)
    shaders: [(u32, u32); 16],
    used: usize,
}
impl RenderReceipt {
    pub(super) fn bind_view(&mut self, id: SubmissionId, view: View) {
        self.evidence.view = Some((id, view));
        self.evidence.objects = self.drawn_objects;
    }
    pub(super) fn record_draw(&mut self, shader: u32, count: u32) {
        // The synchronous backend uses program IDs directly, without an alias table.
        self.record_program(shader, shader, count);
    }
    pub(super) fn record_program(&mut self, shader: u32, canonical: u32, count: u32) {
        if count == 0 {
            return;
        }
        self.drawn_objects += u64::from(count);
        self.largest_batch = self.largest_batch.max(count);
        let e = &mut self.evidence;
        if e.used < e.shaders.len() && !e.shaders[..e.used].iter().any(|&(_, id)| id == canonical) {
            e.shaders[e.used] = (shader, canonical);
            e.used += 1;
        }
    }
    pub fn submission_id(&self) -> Option<SubmissionId> {
        self.evidence.view.map(|(id, _)| id)
    }
    /// Coverage credits only the first key drawn for each distinct program.
    pub fn drew_shader(&self, shader: u32) -> bool {
        self.evidence.shaders[..self.evidence.used]
            .iter()
            .any(|&(key, _)| key == shader)
    }
    /// Check the immutable encoding identity as well as the public diagnostics.
    pub fn submitted_view(&self, id: SubmissionId) -> Option<View> {
        let (recorded, view) = self.evidence.view?;
        (recorded == id
            && self.submitted
            && self.view_submitted
            && !self.presentation_failed
            && self.camera_id == Some(view.camera_id)
            && self.drawn_objects == self.evidence.objects)
            .then_some(view)
    }
}

#[test]
fn aliases_share_one_coverage_slot_without_losing_draw_counts() {
    let mut receipt = RenderReceipt::default();
    for key in 1..=32 {
        receipt.record_program(key, 1, 2);
    }
    receipt.record_program(33, 33, 3);
    assert_eq!(receipt.drawn_objects, 67);
    assert_eq!(receipt.largest_batch, 3);
    assert!(receipt.drew_shader(1) && receipt.drew_shader(33));
    assert!(!(2..=32).any(|key| receipt.drew_shader(key)));
}
