use crossbeam_channel::Sender;
use m4d_app::{DialogProvider, DialogResult};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct DialogQueue {
    pub open_package: VecDeque<Option<PathBuf>>,
    pub save_screenshot: VecDeque<Option<PathBuf>>,
    pub import_file: VecDeque<Option<PathBuf>>,
    pub import_source: VecDeque<Option<PathBuf>>,
    pub folder: VecDeque<Option<PathBuf>>,
    pub save_file: VecDeque<Option<PathBuf>>,
    pub open_file: VecDeque<Option<PathBuf>>,
}

#[derive(Clone, Default)]
pub struct ScriptedDialogProvider {
    pub queue: Arc<Mutex<DialogQueue>>,
}

impl ScriptedDialogProvider {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DialogProvider for ScriptedDialogProvider {
    fn open_package(&self, _start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        let p = self
            .queue
            .lock()
            .unwrap()
            .open_package
            .pop_front()
            .flatten();
        let _ = tx.send(DialogResult::OpenPackage(p));
    }

    fn save_screenshot(
        &self,
        _start_dir: Option<&Path>,
        _default_name: &str,
        tx: Sender<DialogResult>,
    ) {
        let p = self
            .queue
            .lock()
            .unwrap()
            .save_screenshot
            .pop_front()
            .flatten();
        let _ = tx.send(DialogResult::SaveScreenshot(p));
    }

    fn pick_import_source(
        &self,
        channel_idx: usize,
        _start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
    ) {
        let p = self
            .queue
            .lock()
            .unwrap()
            .import_source
            .pop_front()
            .flatten();
        let _ = tx.send(DialogResult::PickImportSource {
            channel_idx,
            path: p,
        });
    }

    fn pick_import_file(
        &self,
        channel_idx: usize,
        _start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
    ) {
        let p = self.queue.lock().unwrap().import_file.pop_front().flatten();
        let _ = tx.send(DialogResult::PickImportFile {
            channel_idx,
            path: p,
        });
    }

    fn pick_folder_as(
        &self,
        _title: &str,
        _start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: fn(Option<PathBuf>) -> DialogResult,
    ) {
        let p = self.queue.lock().unwrap().folder.pop_front().flatten();
        let _ = tx.send(map(p));
    }

    fn save_file_as(
        &self,
        _title: &str,
        _ext: &str,
        _start_dir: Option<&Path>,
        _default_name: &str,
        tx: Sender<DialogResult>,
        map: fn(Option<PathBuf>) -> DialogResult,
    ) {
        let p = self.queue.lock().unwrap().save_file.pop_front().flatten();
        let _ = tx.send(map(p));
    }

    fn open_file_as(
        &self,
        _title: &str,
        _ext: &str,
        _start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: fn(Option<PathBuf>) -> DialogResult,
    ) {
        let p = self.queue.lock().unwrap().open_file.pop_front().flatten();
        let _ = tx.send(map(p));
    }
}
