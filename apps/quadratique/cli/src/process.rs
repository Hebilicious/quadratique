//! What the command line does to the server's process: start it apart from the caller.

use std::process::Command;

/// The server leaves the caller's process group, so a Ctrl-C in the caller's terminal does not reach it.
#[cfg(unix)]
pub fn detach(command: &mut Command) -> &mut Command {
    use std::os::unix::process::CommandExt;

    command.process_group(0)
}

#[cfg(windows)]
pub fn detach(command: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;

    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    command.creation_flags(CREATE_NEW_PROCESS_GROUP)
}

/// The device and inode of a file.
#[cfg(unix)]
pub type FileId = (u64, u64);

#[cfg(unix)]
pub fn file_id(path: &std::path::Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;

    std::fs::metadata(path)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}
