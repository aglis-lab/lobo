//! Native open dialogs (`NSOpenPanel` on macOS, `IFileOpenDialog` on Windows, the XDG Desktop
//! Portal on Linux), awaited from UI tasks: `spawn(async { pick_folder("Open project").await })`.

use std::path::PathBuf;

/// Asks the user for a folder; `None` if they cancel.
pub async fn pick_folder(title: &str) -> Option<PathBuf> {
  let dialog = rfd::AsyncFileDialog::new().set_title(title);
  dialog.pick_folder().await.map(|f| f.path().to_path_buf())
}

/// Asks the user for one file, offering `filters` as `(name, extensions)` pairs
/// (`[("Scenes", &["json5"][..])]`); no filters shows every file. `None` if they cancel.
pub async fn pick_file(title: &str, filters: &[(&str, &[&str])]) -> Option<PathBuf> {
  let dialog =
    filters.iter().fold(rfd::AsyncFileDialog::new().set_title(title), |d, (name, exts)| {
      d.add_filter(*name, exts)
    });
  dialog.pick_file().await.map(|f| f.path().to_path_buf())
}
