use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use super::{Firsts, UsageEvent, first_seen};

pub(super) struct Lines<R> {
    reader: BufReader<R>,
    line: String,
}

impl Lines<File> {
    pub fn open(path: &Path) -> io::Result<Self> {
        File::open(path).map(Self::new)
    }
}

impl<R: Read> Lines<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader: BufReader::with_capacity(64 * 1024, reader),
            line: String::new(),
        }
    }

    pub fn next(&mut self) -> io::Result<Option<&str>> {
        self.line.clear();
        if self.reader.read_line(&mut self.line)? == 0 {
            return Ok(None);
        }
        Ok(Some(&self.line))
    }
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
