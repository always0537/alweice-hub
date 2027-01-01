use std::collections::HashMap;

use crate::ids::new_hex_id;

#[cfg(test)]
mod tests;

struct Entry<T> {
    value: T,
    issued_seq: u64,
    expires_at: i64,
}

pub struct ShortLived<T> {
    life_secs: i64,
    most: usize,
    next_seq: u64,
    entries: HashMap<String, Entry<T>>,
}

impl<T> ShortLived<T> {
    pub fn new(life_secs: i64, most: usize) -> ShortLived<T> {
        ShortLived {
            life_secs,
            most,
            next_seq: 0,
            entries: HashMap::new(),
        }
    }

    pub fn issue(&mut self, value: T, now: i64) -> String {
        self.drop_expired(now);
        while self.entries.len() >= self.most {
            let Some(oldest) = self.first_issued() else {
                break;
            };
            self.entries.remove(&oldest);
        }
        let token = new_hex_id();
        let entry = Entry {
            value,
            issued_seq: self.next_seq,
            expires_at: now + self.life_secs,
        };
        self.next_seq += 1;
        self.entries.insert(token.clone(), entry);
        token
    }

    fn first_issued(&self) -> Option<String> {
        self.entries
            .iter()
            .min_by_key(|(_, e)| e.issued_seq)
            .map(|(token, _)| token.clone())
    }

    pub fn drop_expired(&mut self, now: i64) {
        self.entries.retain(|_, e| e.expires_at > now);
    }

    pub fn get(&self, token: &str, now: i64) -> Option<&T> {
        self.entries
            .get(token)
            .filter(|e| e.expires_at > now)
            .map(|e| &e.value)
    }

    pub fn get_mut(&mut self, token: &str, now: i64) -> Option<&mut T> {
        self.entries
            .get_mut(token)
            .filter(|e| e.expires_at > now)
            .map(|e| &mut e.value)
    }

    pub fn start_again(&mut self, token: &str, now: i64) {
        if let Some(entry) = self.entries.get_mut(token) {
            entry.expires_at = now + self.life_secs;
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &T)> {
        self.entries.iter().map(|(t, e)| (t.as_str(), &e.value))
    }
}
