//! Commit the reload instructions before making the signed replacement visible.
//! No callback from the outgoing DLL may survive its unload.
use super::CHANGED_FILE;
use larp_net::same_build;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub(crate) fn write_note(path: &Path, text: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut tmp = tempfile::NamedTempFile::new_in(
            path.parent()
                .ok_or_else(|| io::Error::other("missing directory"))?,
        )?;
        tmp.write_all(text.as_bytes())?;
        tmp.persist(path).map_err(|e| e.error)?;
    }
    #[cfg(not(windows))]
    fs::write(path, text)?;
    Ok(())
}

pub(super) struct Handoff<'a> {
    dir: &'a Path,
    mods: &'a Path,
    previous: Option<u32>,
    committed: bool,
}

impl<'a> Handoff<'a> {
    pub(super) fn prepare(
        dir: &'a Path,
        mods: &'a Path,
        target: &str,
        build: u32,
        changes: u32,
    ) -> io::Result<Self> {
        if target.is_empty() || target.len() > 2048 || target.contains(['\r', '\n']) {
            return Err(io::Error::other("invalid rejoin target"));
        }
        fs::create_dir_all(dir)?;
        let notes = Self {
            dir,
            mods,
            previous: same_build::pinned(mods),
            committed: false,
        };
        write_note(
            &dir.join(CHANGED_FILE),
            &format!("{} {build} {changes}", super::BUILD),
        )?;
        write_note(&mods.join(same_build::PIN_FILE), &format!("{build}\n"))?;
        write_note(&dir.join(crate::net::REJOIN_FILE), target)?;
        Ok(notes)
    }

    pub(super) fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for Handoff<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let _ = fs::remove_file(self.dir.join(CHANGED_FILE));
        let _ = fs::remove_file(self.dir.join(crate::net::REJOIN_FILE));
        if let Some(build) = self.previous {
            let _ = same_build::pin(self.mods, build);
        } else {
            same_build::unpin(self.mods);
        }
    }
}

#[cfg(windows)]
pub(super) fn observe(
    dir: &Path,
    receipt: &larp_net::counts::switch_receipt::Receipt,
) -> io::Result<()> {
    use std::{
        io::Read,
        os::windows::fs::OpenOptionsExt,
        process::{Command, Stdio},
    };
    const CHECK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fastermp-join-check.exe"));
    if CHECK.is_empty() {
        return Err(io::Error::other("no receipt checker"));
    }
    let cache = dir.join("update");
    fs::create_dir_all(&cache)?;
    let file = cache.join("fastermp-join-check.exe");
    // Use only the helper bundled with this signed update. Keep the image
    // read-locked through process creation, including on subsequent switches.
    let check = || -> io::Result<fs::File> {
        let mut input = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)?;
        let mut bytes = Vec::new();
        (&mut input)
            .take(CHECK.len() as u64 + 1)
            .read_to_end(&mut bytes)?;
        if bytes != CHECK {
            return Err(io::Error::other("different checker"));
        }
        Ok(input)
    };
    let _image = check().or_else(|_| -> io::Result<_> {
        let mut tmp = tempfile::NamedTempFile::new_in(&cache)?;
        tmp.write_all(CHECK)?;
        tmp.persist(&file).map_err(|e| e.error)?;
        check()
    })?;
    let mut child = Command::new(file.canonicalize()?)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("receipt pipe unavailable"))?;
    pipe.write_all(&serde_json::to_vec(receipt)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_install_restores_the_previous_pin_and_removes_both_notes() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        same_build::pin(dir, 199).unwrap();
        let notes = Handoff::prepare(dir, dir, "example:1234 pin", 198, 1).unwrap();
        assert_eq!(same_build::pinned(dir), Some(198));
        assert_eq!(
            fs::read_to_string(dir.join(crate::net::REJOIN_FILE)).unwrap(),
            "example:1234 pin"
        );
        drop(notes);
        assert_eq!(same_build::pinned(dir), Some(199));
        assert!(!dir.join(CHANGED_FILE).exists());
        assert!(!dir.join(crate::net::REJOIN_FILE).exists());
        fs::create_dir(dir.join(crate::net::REJOIN_FILE)).unwrap();
        assert!(Handoff::prepare(dir, dir, "example:1234 pin", 198, 1).is_err());
        assert_eq!(same_build::pinned(dir), Some(199));
        assert!(!dir.join(CHANGED_FILE).exists());
    }
    #[test]
    fn successful_install_preserves_destination_pin_story_and_loop_guard() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        let receipt = "example:1234 pin story";
        Handoff::prepare(dir, dir, receipt, 199, 2)
            .unwrap()
            .commit();
        assert_eq!(same_build::pinned(dir), Some(199));
        assert_eq!(
            fs::read_to_string(dir.join(crate::net::REJOIN_FILE)).unwrap(),
            receipt
        );
        assert_eq!(
            fs::read_to_string(dir.join(CHANGED_FILE)).unwrap(),
            format!("{} 199 2", super::super::BUILD)
        );
    }
}
