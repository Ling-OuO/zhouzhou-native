use zhouzhou_domain::SongLibrary;

use crate::CoreRuntime;

#[derive(Clone, Debug)]
pub struct LibraryTxSnapshot {
    library: SongLibrary,
    revision: u64,
    data_revision: u64,
    library_revision: u64,
}

impl CoreRuntime {
    pub fn library_tx_snapshot(&self) -> LibraryTxSnapshot {
        LibraryTxSnapshot {
            library: self.library.clone(),
            revision: self.revision,
            data_revision: self.data_revision,
            library_revision: self.library_revision,
        }
    }

    pub fn library_tx_restore(&mut self, snapshot: LibraryTxSnapshot) {
        self.library = snapshot.library;
        self.revision = snapshot.revision;
        self.data_revision = snapshot.data_revision;
        self.library_revision = snapshot.library_revision;
        self.clear_caches(true);
    }
}
