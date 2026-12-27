use crossbeam_channel::{Receiver, Sender, unbounded};
use m4d_annotations::TiffExportLayout;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type DialogMapFn = Box<dyn FnOnce(Option<PathBuf>) -> DialogResult + Send>;

#[derive(Debug, Clone)]
pub enum DialogResult {
    OpenPackage(Option<PathBuf>),
    SaveScreenshot(Option<PathBuf>),
    PickImportSource {
        row_id: u64,
        path: Option<PathBuf>,
    },
    PickImportFiles {
        row_id: u64,
        paths: Option<Vec<PathBuf>>,
    },
    PickPackageOutputDir(Option<PathBuf>),
    PickSaveDatasetDir {
        modal_id: u64,
        path: Option<PathBuf>,
    },
    ExportSegTiff {
        channel_id: u32,
        first_t: u32,
        path: Option<PathBuf>,
    },
    ExportSegTiffDir {
        channel_id: u32,
        first_t: u32,
        last_t: u32,
        layout: TiffExportLayout,
        path: Option<PathBuf>,
    },
    LoadSegSqlite(Option<PathBuf>),
    SaveSegSqlite(Option<PathBuf>),
    LoadTracksSqlite(Option<PathBuf>),
    ImportTracksCsv(Option<PathBuf>),
    ExportTracksCsv {
        channel_id: u32,
        path: Option<PathBuf>,
    },
    SaveTracksSqlite(Option<PathBuf>),
    LoadRoisSqlite(Option<PathBuf>),
    SaveRoisSqlite(Option<PathBuf>),
    ImportFijiRois(Option<PathBuf>),
    ExportFijiRois(Option<PathBuf>),
    ExportResultsCsv(Option<PathBuf>),
    ExportPlotCsv(Option<PathBuf>),
}

pub trait DialogProvider: Send + Sync {
    fn open_package(&self, start_dir: Option<&Path>, tx: Sender<DialogResult>);
    fn save_screenshot(
        &self,
        start_dir: Option<&Path>,
        default_name: &str,
        tx: Sender<DialogResult>,
    );
    fn pick_import_source(&self, row_id: u64, start_dir: Option<&Path>, tx: Sender<DialogResult>);
    fn pick_import_files(&self, row_id: u64, start_dir: Option<&Path>, tx: Sender<DialogResult>);
    fn pick_folder_as(
        &self,
        title: &str,
        start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    );
    fn save_file_as(
        &self,
        title: &str,
        exts: &[&str],
        start_dir: Option<&Path>,
        default_name: &str,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    );
    fn open_file_as(
        &self,
        title: &str,
        exts: &[&str],
        start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    );
}

pub struct NativeDialogProvider {
    wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl NativeDialogProvider {
    pub fn new(wakeup: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        Self { wakeup }
    }

    fn clone_wakeup(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.wakeup.clone()
    }
}

fn notify_wakeup(wakeup: Option<&Arc<dyn Fn() + Send + Sync>>) {
    if let Some(w) = wakeup {
        w();
    }
}

impl DialogProvider for NativeDialogProvider {
    fn open_package(&self, start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        let dir = start_dir.map(Path::to_path_buf);
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title("Open .m4d Package");
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            #[cfg(target_os = "macos")]
            let picked = dialog
                .add_filter("Mirante4D Package", &["m4d"])
                .pick_file_or_folder();
            #[cfg(not(target_os = "macos"))]
            let picked = dialog.pick_folder();
            let _ = tx.send(DialogResult::OpenPackage(picked));
            notify_wakeup(wakeup.as_ref());
        });
    }

    fn save_screenshot(
        &self,
        start_dir: Option<&Path>,
        default_name: &str,
        tx: Sender<DialogResult>,
    ) {
        let dir = start_dir.map(Path::to_path_buf);
        let name = default_name.to_string();
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Save Screenshot")
                .add_filter("PNG", &["png"])
                .set_file_name(&name);
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            let picked = dialog.save_file();
            let _ = tx.send(DialogResult::SaveScreenshot(picked));
            notify_wakeup(wakeup.as_ref());
        });
    }

    fn pick_import_source(&self, row_id: u64, start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        let dir = start_dir.map(Path::to_path_buf);
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title("Select Source Folder");
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            let picked = dialog.pick_folder();
            let _ = tx.send(DialogResult::PickImportSource {
                row_id,
                path: picked,
            });
            notify_wakeup(wakeup.as_ref());
        });
    }

    fn pick_import_files(&self, row_id: u64, start_dir: Option<&Path>, tx: Sender<DialogResult>) {
        let dir = start_dir.map(Path::to_path_buf);
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Select TIFF or MRC Files")
                .add_filter("Microscopy", &["tif", "tiff", "mrc", "rec", "st", "map"]);
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            let picked = dialog.pick_files();
            let _ = tx.send(DialogResult::PickImportFiles {
                row_id,
                paths: picked,
            });
            notify_wakeup(wakeup.as_ref());
        });
    }

    fn pick_folder_as(
        &self,
        title: &str,
        start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    ) {
        let title = title.to_string();
        let dir = start_dir.map(Path::to_path_buf);
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title(&title);
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            let _ = tx.send(map(dialog.pick_folder()));
            notify_wakeup(wakeup.as_ref());
        });
    }

    fn save_file_as(
        &self,
        title: &str,
        exts: &[&str],
        start_dir: Option<&Path>,
        default_name: &str,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    ) {
        let title = title.to_string();
        let exts: Vec<String> = exts.iter().map(|s| s.to_string()).collect();
        let label = exts.join("/");
        let dir = start_dir.map(Path::to_path_buf);
        let name = default_name.to_string();
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let ext_refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
            let mut dialog = rfd::FileDialog::new()
                .set_title(&title)
                .add_filter(&label, &ext_refs)
                .set_file_name(&name);
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            let _ = tx.send(map(dialog.save_file()));
            notify_wakeup(wakeup.as_ref());
        });
    }

    fn open_file_as(
        &self,
        title: &str,
        exts: &[&str],
        start_dir: Option<&Path>,
        tx: Sender<DialogResult>,
        map: DialogMapFn,
    ) {
        let title = title.to_string();
        let exts: Vec<String> = exts.iter().map(|s| s.to_string()).collect();
        let label = exts.join("/");
        let dir = start_dir.map(Path::to_path_buf);
        let wakeup = self.clone_wakeup();
        std::thread::spawn(move || {
            let ext_refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
            let mut dialog = rfd::FileDialog::new()
                .set_title(&title)
                .add_filter(&label, &ext_refs);
            if let Some(d) = dir {
                dialog = dialog.set_directory(d);
            }
            let _ = tx.send(map(dialog.pick_file()));
            notify_wakeup(wakeup.as_ref());
        });
    }
}

pub struct DialogChannel {
    pub tx: Sender<DialogResult>,
    pub rx: Receiver<DialogResult>,
}

impl Default for DialogChannel {
    fn default() -> Self {
        let (tx, rx) = unbounded();
        Self { tx, rx }
    }
}
