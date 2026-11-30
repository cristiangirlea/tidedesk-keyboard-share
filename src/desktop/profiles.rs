use super::{Mode, settings::directory};
use anyhow::{Context, Result, ensure};
use std::{fs, io::Write};

#[derive(Clone)]
pub(super) struct Profile {
    pub number: usize,
    pub name: String,
    pub digit: usize,
    pub mode: Mode,
}

#[derive(Default, Clone)]
pub(super) struct Profiles(pub Vec<Profile>);

impl Profiles {
    pub fn load() -> Result<Self> {
        let dir = directory()?;
        let path = dir.join("routing.tsv");
        if path.try_exists()? {
            let mut profiles = Vec::new();
            for line in fs::read_to_string(path)?.lines() {
                let mut fields = line.splitn(4, '\t');
                let number = fields.next().context("Missing guest")?.parse()?;
                let digit = fields.next().context("Missing shortcut")?.parse()?;
                let mode = Mode(fields.next().context("Missing input mode")?.parse()?);
                let name = fields.next().context("Missing computer name")?.to_owned();
                ensure!(digit <= 9 && mode.0 <= 3, "Invalid routing profile");
                profiles.push(Profile {
                    number,
                    name,
                    digit,
                    mode,
                });
            }
            return Ok(Self(profiles));
        }
        let mut profiles = Vec::new();
        if dir.try_exists()? {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.extension().is_none_or(|e| e != "profile") {
                    continue;
                }
                let data = fs::read_to_string(path)?;
                let mut lines = data.lines();
                if let (Some(name), Some(digit), Some(mode)) = (
                    lines.next(),
                    lines.next().and_then(|v| v.parse::<usize>().ok()),
                    lines.next().and_then(|v| v.parse::<u8>().ok()),
                ) {
                    if digit <= 9 && mode <= 3 {
                        profiles.push(Profile {
                            number: 0,
                            name: name.into(),
                            digit,
                            mode: Mode(mode),
                        });
                    }
                }
            }
        }
        Ok(Self(profiles))
    }
    pub fn save(&self) -> Result<()> {
        let dir = directory()?;
        fs::create_dir_all(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        for p in &self.0 {
            ensure!(
                !p.name.contains(['\r', '\n', '\t']),
                "Invalid computer name"
            );
            writeln!(file, "{}\t{}\t{}\t{}", p.number, p.digit, p.mode.0, p.name)?;
        }
        file.as_file().sync_all()?;
        file.persist(dir.join("routing.tsv"))?;
        Ok(())
    }
    pub fn find(&self, number: usize, name: &str) -> Option<&Profile> {
        self.0.iter().find(|p| {
            if p.number != 0 && number != 0 {
                p.number == number
            } else {
                p.name == name
            }
        })
    }
    pub fn shortcut(&self, number: usize, name: &str) -> usize {
        if let Some(p) = self.find(number, name) {
            return p.digit;
        }
        if (1..=9).contains(&number) && !self.0.iter().any(|p| p.digit == number) {
            number
        } else {
            0
        }
    }
    pub fn remove(&mut self, number: usize, name: &str) {
        self.0.retain(|p| {
            if p.number != 0 && number != 0 {
                p.number != number
            } else {
                p.name != name
            }
        });
    }
    pub fn assign(&mut self, p: Profile) {
        self.remove(p.number, &p.name);
        if p.digit != 0 {
            for other in &mut self.0 {
                if other.digit == p.digit {
                    other.digit = 0;
                }
            }
        }
        self.0.push(p)
    }
}
