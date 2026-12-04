pub mod dialogs;
pub mod harness;

pub use dialogs::ScriptedDialogProvider;
pub use harness::E2eApp;

use m4d_render::GpuContext;
use m4d_testkit::packages::{build_4d_series_pkg, build_multi_channel_2lod_pkg};
use std::path::PathBuf;
use std::sync::OnceLock;
use tempfile::TempDir;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();
static SHARED_FIXTURES: OnceLock<SharedFixtures> = OnceLock::new();

pub fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}

pub struct SharedFixtures {
    _dir: TempDir,
    pub multi_2lod: PathBuf,
    pub series_4d_4: PathBuf,
}

pub fn shared_fixtures() -> &'static SharedFixtures {
    SHARED_FIXTURES.get_or_init(|| {
        let dir = tempfile::tempdir().expect("shared fixtures tempdir");
        let multi_2lod = build_multi_channel_2lod_pkg(dir.path());
        let series_4d_4 = build_4d_series_pkg(dir.path(), 4);
        SharedFixtures {
            _dir: dir,
            multi_2lod,
            series_4d_4,
        }
    })
}
