//! A preparation spans reads, decoding, GPU uploads, then actual camera submissions.
#![forbid(unsafe_code)]

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PreparedGeneration(pub u64);

impl PreparedGeneration {
    pub fn next(self) -> Self {
        Self(
            self.0
                .checked_add(1)
                .expect("preparation generations exhausted"),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelRetention {
    ReleaseAfterUpload,
    KeepCpuReadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceStage {
    PendingRead,
    Read,
    Decoded,
    Uploaded { generation: PreparedGeneration },
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CameraId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CameraActivity {
    Active,
    Dormant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadinessReceipt {
    pub generation: PreparedGeneration,
    pub camera: CameraId,
    /// Capture with `ReadinessTracker::camera_activation` when issuing the work.
    pub activation: u64,
    pub frame: u64,
}

struct Camera {
    activity: CameraActivity,
    activation: u64,
    last_submitted_frame: Option<u64>,
    receipt: Option<ReadinessReceipt>,
}

/// One tracker per scene sequence. Pass the generation captured at the start of
/// work, not the one observed when an asynchronous result arrives.
pub struct ReadinessTracker {
    generation: PreparedGeneration,
    last_activation: u64,
    required: HashMap<String, ResourceStage>,
    cameras: HashMap<CameraId, Camera>,
}

impl Default for ReadinessTracker {
    fn default() -> Self {
        Self::new(PreparedGeneration(1))
    }
}

impl ReadinessTracker {
    pub fn new(generation: PreparedGeneration) -> Self {
        Self {
            generation,
            last_activation: 0,
            required: HashMap::new(),
            cameras: HashMap::new(),
        }
    }
    pub fn generation(&self) -> PreparedGeneration {
        self.generation
    }

    /// Atomically replace the requirements. Even reused cameras and assets start cold.
    pub fn prepare<S: Into<String>>(
        &mut self,
        resources: impl IntoIterator<Item = S>,
        cameras: impl IntoIterator<Item = (CameraId, CameraActivity)>,
    ) -> PreparedGeneration {
        self.generation = self.generation.next();
        self.required.clear();
        self.cameras.clear();
        for name in resources {
            self.required
                .insert(name.into(), ResourceStage::PendingRead);
        }
        for (id, activity) in cameras {
            self.set_camera(id, activity);
        }
        self.generation
    }

    /// Activity changes invalidate the receipt but never rewind a camera's
    /// frame counter within this preparation. Repeating the same state is inert.
    pub fn set_camera(&mut self, id: CameraId, activity: CameraActivity) {
        let camera = self.cameras.entry(id).or_insert(Camera {
            activity: CameraActivity::Dormant,
            activation: 0,
            last_submitted_frame: None,
            receipt: None,
        });
        if camera.activity == activity {
            return;
        }
        if activity == CameraActivity::Active {
            self.last_activation = self
                .last_activation
                .checked_add(1)
                .expect("camera activations exhausted");
            camera.activation = self.last_activation;
        }
        camera.activity = activity;
        camera.receipt = None;
    }

    /// Forget a retired camera without rewinding the activation sequence.
    pub fn retire_camera(&mut self, id: CameraId) {
        self.cameras.remove(&id);
    }

    pub fn tracked_cameras(&self) -> usize {
        self.cameras.len()
    }

    /// Ticket for work starting now. Dormant and unknown cameras have none.
    pub fn camera_activation(&self, id: CameraId) -> Option<u64> {
        let camera = self.cameras.get(&id)?;
        (camera.activity == CameraActivity::Active).then_some(camera.activation)
    }

    pub fn stage(&self, name: &str) -> Option<&ResourceStage> {
        self.required.get(name)
    }

    /// Reject missing resources, stale work and skipped stages. A failure is
    /// terminal until the next preparation, even if a late upload succeeds.
    pub fn advance(
        &mut self,
        generation: PreparedGeneration,
        name: &str,
        next: ResourceStage,
    ) -> bool {
        use ResourceStage::*;
        if generation != self.generation {
            return false;
        }
        let Some(stage) = self.required.get_mut(name) else {
            return false;
        };
        match (&*stage, &next) {
            (Failed(_), _) => return false,
            (_, Failed(_)) | (PendingRead, Read) | (Read, Decoded) => (),
            (
                Decoded,
                Uploaded {
                    generation: uploaded,
                },
            ) if *uploaded == generation => (),
            _ => return false,
        }
        *stage = next;
        true
    }

    fn uploaded(&self) -> bool {
        let expected = ResourceStage::Uploaded {
            generation: self.generation,
        };
        self.required.values().all(|stage| *stage == expected)
    }

    pub fn submit(&mut self, receipt: ReadinessReceipt) -> bool {
        if receipt.generation != self.generation || !self.uploaded() {
            return false;
        }
        let Some(camera) = self.cameras.get_mut(&receipt.camera) else {
            return false;
        };
        if camera.activity != CameraActivity::Active
            || camera.activation != receipt.activation
            || camera
                .last_submitted_frame
                .is_some_and(|last| last >= receipt.frame)
        {
            return false;
        }
        camera.last_submitted_frame = Some(receipt.frame);
        camera.receipt = Some(receipt);
        true
    }

    pub fn receipt(&self, camera: CameraId) -> Option<ReadinessReceipt> {
        self.cameras.get(&camera)?.receipt
    }

    pub fn is_ready(&self) -> bool {
        self.uploaded()
            && self.cameras.values().all(|camera| {
                camera.activity == CameraActivity::Dormant
                    || camera
                        .receipt
                        .is_some_and(|r| r.generation == self.generation)
            })
    }
}
