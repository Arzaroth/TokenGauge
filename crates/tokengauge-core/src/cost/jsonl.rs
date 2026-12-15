use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use super::{Firsts, UsageEvent, first_seen};

#[derive(Default)]
pub(super) struct LineBuffer(String);

impl LineBuffer {
    pub fn read(&mut self, reader: &mut impl BufRead) -> io::Result<Option<&str>> {
        self.0.clear();
        if reader.read_line(&mut self.0)? == 0 {
            return Ok(None);
        }
        Ok(Some(&self.0))
    }
}

pub(super) fn open(path: &Path) -> io::Result<BufReader<File>> {
    Ok(BufReader::with_capacity(64 * 1024, File::open(path)?))
}

pub(super) fn merge_firsts(firsts: &mut Firsts, file: Firsts) {
    for (session, at) in file {
        first_seen(firsts, &session, at);
    }
}

#[derive(Default)]
pub(super) struct FileEvents {
    pub firsts: Firsts,
    pub events: Vec<UsageEvent>,
    keys: HashSet<u64>,
}

impl FileEvents {
    pub fn insert(&mut self, seen: &HashSet<u64>, key: u64) -> bool {
        !seen.contains(&key) && self.keys.insert(key)
    }

    pub fn commit(
        self,
        seen: &mut HashSet<u64>,
        firsts: &mut Firsts,
        events: &mut Vec<UsageEvent>,
    ) {
        seen.extend(self.keys);
        merge_firsts(firsts, self.firsts);
        events.extend(self.events);
    }
}
