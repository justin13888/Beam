//! The order a scan indexes a library's files in (issue #653): the order
//! someone would browse it, so a library is useful long before its first
//! scan ends.
//!
//! [`BrowseOrder`] is the pure half: every file to index, handed out in
//! rounds from what its path and size say. [`BrowseQueue`] is a scan's: it
//! reads where the library's viewers are again before each round, so a scan
//! that takes days follows what is watched while it runs.

use std::cmp::Reverse;
use std::collections::{BTreeMap, VecDeque};

use super::*;

/// The title a path belongs to, ordered by name, films and shows together.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct TitleKey {
    /// The title's identity key or, for a file no rule can classify, the
    /// folder it is in.
    name: String,
    kind: TitleKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum TitleKind {
    Film,
    Show,
    /// The files of one folder that name no title. They take their turns
    /// one by one like a show's episodes, so a folder of them cannot hold
    /// the library up either.
    Unclassified,
}

/// Where a file sits within its title, in the order it is watched.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Film,
    Episode {
        /// Season 0 comes after every numbered season: a show's first
        /// episode is not a special.
        special: bool,
        season: u32,
        episode: u32,
    },
    Named(String),
}

/// What a path says about a file's turn.
struct Reading {
    title: TitleKey,
    place: Place,
    /// Set for one piece of a film split across files or copied as a disc.
    piece: Option<Piece>,
}

/// One piece of a source of several files: a film is not watchable without
/// all of them, so they are indexed together. The pieces of one edition are
/// one source ([`MovieInference::part_number`]).
struct Piece {
    edition: Option<String>,
    part: Option<u32>,
}

fn read_path(rel: &Path) -> Reading {
    match infer_media(rel) {
        MediaInference::Movie(MovieInference {
            title,
            edition,
            part_number,
        }) => Reading {
            title: TitleKey {
                name: title.identity_key(),
                kind: TitleKind::Film,
            },
            place: Place::Film,
            piece: (part_number.is_some() || disc_stream_kind(rel).is_some()).then_some(Piece {
                edition,
                part: part_number,
            }),
        },
        MediaInference::Episode(EpisodeInference {
            series,
            season,
            first_episode,
            ..
        }) => Reading {
            title: TitleKey {
                name: series.identity_key(),
                kind: TitleKind::Show,
            },
            place: Place::Episode {
                special: season == 0,
                season,
                episode: first_episode,
            },
            piece: None,
        },
        MediaInference::Unclassifiable(_) => Reading {
            title: TitleKey {
                name: rel
                    .parent()
                    .map(|folder| folder.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                kind: TitleKind::Unclassified,
            },
            place: Place::Named(
                rel.file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            ),
            piece: None,
        },
    }
}

/// The vertical resolution the file's name states, or else its folder's.
fn stated_resolution(rel: &Path) -> Option<u32> {
    let folder = rel.parent().and_then(Path::file_name);
    [rel.file_stem(), folder]
        .into_iter()
        .flatten()
        .find_map(|name| resolution_in(&name.to_string_lossy()))
}

/// The vertical resolution `name` states. A line count wins over a
/// marketing name: `UHD.BluRay.1080p` is a 1080p encode of a UHD disc.
fn resolution_in(name: &str) -> Option<u32> {
    let words = || name.split(|c: char| !c.is_ascii_alphanumeric());
    let lines = words().find_map(|word| {
        let digits = word.strip_suffix(['p', 'P', 'i', 'I'])?;
        let is_line_count = (3..=4).contains(&digits.len());
        is_line_count.then(|| digits.parse().ok()).flatten()
    });
    lines.or_else(|| {
        words().find_map(|word| match word.to_ascii_lowercase().as_str() {
            "8k" => Some(4320),
            "4k" | "uhd" => Some(2160),
            _ => None,
        })
    })
}

/// A walked file, as [`BrowseOrder::new`] takes it.
#[derive(Debug, Clone)]
pub(super) struct OrderedFile {
    pub(super) path: PathBuf,
    /// Its size in bytes, zero when it could not be stat'ed.
    pub(super) size: u64,
    /// Whether the scan has nothing to index for it: it is indexed as it
    /// is. It is never handed out, but its episode keeps its number, so a
    /// show an interrupted scan got further into does not start level with
    /// one it had barely begun.
    pub(super) settled: bool,
}

/// One version of a film or an episode: its file, or a split film's files in
/// the order they play.
#[derive(Default)]
struct Version {
    files: Vec<(Option<u32>, OrderedFile)>,
    resolution: Option<u32>,
}

impl Version {
    fn add(&mut self, part: Option<u32>, rel: &Path, file: OrderedFile) {
        self.resolution = self.resolution.max(stated_resolution(rel));
        self.files.push((part, file));
    }

    fn size(&self) -> u64 {
        self.files.iter().map(|(_, file)| file.size).sum()
    }

    /// The files still to index, in play order: by part, then disc by disc,
    /// each disc's as its main title plays them, which is how they came.
    fn into_pending(mut self) -> Vec<PathBuf> {
        self.files.sort_by(|(a_part, a), (b_part, b)| {
            (a_part, a.path.parent()).cmp(&(b_part, b.path.parent()))
        });
        self.files
            .into_iter()
            .filter(|(_, file)| !file.settled)
            .map(|(_, file)| file.path)
            .collect()
    }
}

/// Every version of one film or episode.
#[derive(Default)]
struct Versions {
    whole: Vec<Version>,
    /// Split sources, by edition.
    split: BTreeMap<Option<String>, Version>,
}

impl Versions {
    /// Highest quality first: by resolution when every version states one,
    /// then by size. Where one does not, size alone decides between them
    /// all, so a large file is not put last for having a plain name.
    fn best_first(self) -> Vec<Version> {
        let mut versions = self.whole;
        versions.extend(self.split.into_values());
        let all_stated = versions.iter().all(|v| v.resolution.is_some());
        versions.sort_by_key(|v| {
            let resolution = if all_stated { v.resolution } else { None };
            Reverse((resolution, v.size()))
        });
        versions
    }
}

/// One turn of a title: a version of a film or an episode still to index.
#[derive(Debug)]
struct Turn {
    /// How many better versions there are.
    tier: usize,
    /// How many of the title's films or episodes come before this one.
    depth: usize,
    place: Place,
    files: Vec<PathBuf>,
}

/// Where each show's viewers are: when it was last played, and the episode.
#[derive(Debug, Default)]
pub(super) struct Viewers(HashMap<TitleKey, (DateTime<Utc>, Place)>);

impl Viewers {
    /// Read from the files last played, each a path relative to the library
    /// root and when. Of several for one show the latest played counts, then
    /// the furthest in.
    pub(super) fn new<'a>(played: impl IntoIterator<Item = (&'a Path, DateTime<Utc>)>) -> Self {
        let mut viewers: HashMap<TitleKey, (DateTime<Utc>, Place)> = HashMap::new();
        for (rel, at) in played {
            let Reading { title, place, .. } = read_path(rel);
            if title.kind != TitleKind::Show {
                continue;
            }
            let here = (at, place);
            match viewers.get_mut(&title) {
                Some(latest) if *latest >= here => {}
                Some(latest) => *latest = here,
                None => {
                    viewers.insert(title, here);
                }
            }
        }
        Self(viewers)
    }
}

/// The files of a library still to index, handed out in rounds.
///
/// The first round is the best version of every film and of every show's
/// first episode. Each later one takes one more episode of every show being
/// watched, from where its viewer is, then of every other show that has not
/// got further already. Once every film and episode has its best version,
/// the rounds start over for the second best, and so on. Every file is
/// handed out exactly once.
#[derive(Debug)]
pub(super) struct BrowseOrder {
    /// What each title has left, ordered by tier and then place.
    titles: BTreeMap<TitleKey, Vec<Turn>>,
    tier: usize,
    /// The depth the next round reaches.
    depth: usize,
}

impl BrowseOrder {
    /// Order `files`, whose paths are beneath the library `root`.
    pub(super) fn new(root: &Path, files: impl IntoIterator<Item = OrderedFile>) -> Self {
        let mut read: BTreeMap<TitleKey, BTreeMap<Place, Versions>> = BTreeMap::new();
        for file in files {
            let rel = relative_to(root, &file.path).to_path_buf();
            let Reading {
                title,
                place,
                piece,
            } = read_path(&rel);
            let versions = read.entry(title).or_default().entry(place).or_default();
            match piece {
                Some(Piece { edition, part }) => {
                    versions
                        .split
                        .entry(edition)
                        .or_default()
                        .add(part, &rel, file);
                }
                None => {
                    let mut version = Version::default();
                    version.add(None, &rel, file);
                    versions.whole.push(version);
                }
            }
        }
        let titles = read
            .into_iter()
            .filter_map(|(title, places)| {
                let mut turns = Vec::new();
                for (depth, (place, versions)) in places.into_iter().enumerate() {
                    for (tier, version) in versions.best_first().into_iter().enumerate() {
                        let files = version.into_pending();
                        if !files.is_empty() {
                            turns.push(Turn {
                                tier,
                                depth,
                                place: place.clone(),
                                files,
                            });
                        }
                    }
                }
                turns.sort_by_key(|turn| (turn.tier, turn.depth));
                (!turns.is_empty()).then_some((title, turns))
            })
            .collect();
        Self {
            titles,
            tier: 0,
            depth: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.titles.is_empty()
    }

    /// The next round's files, given where the library's viewers are now;
    /// empty only once every file has been handed out.
    pub(super) fn next_round(&mut self, viewers: &Viewers) -> Vec<PathBuf> {
        let Some(tier) = self.titles.values().map(|turns| turns[0].tier).min() else {
            return Vec::new();
        };
        if tier != self.tier {
            self.tier = tier;
            self.depth = 0;
        }
        // The first round a title takes a turn in: a show being watched is
        // in every one after the first.
        let due = |title: &TitleKey, turns: &[Turn]| {
            let next = &turns[0];
            (next.tier == tier).then(|| match viewers.0.get(title) {
                Some(_) => next.depth.min(1),
                None => next.depth,
            })
        };
        let earliest = self
            .titles
            .iter()
            .filter_map(|(title, turns)| due(title, turns))
            .min()
            .unwrap_or_default();
        let round = self.depth.max(earliest);
        self.depth = round + 1;

        let mut taking: Vec<TitleKey> = self
            .titles
            .iter()
            .filter(|(title, turns)| due(title, turns).is_some_and(|due| due <= round))
            .map(|(title, _)| title.clone())
            .collect();
        // The latest watched first; the sort is stable, so every other title
        // keeps its place by name.
        taking.sort_by_key(|title| Reverse(viewers.0.get(title).map(|(at, _)| *at)));

        let mut files = Vec::new();
        for title in taking {
            let Some(turns) = self.titles.get_mut(&title) else {
                continue;
            };
            let next = match viewers.0.get(&title) {
                Some((_, viewer)) if turns[0].depth > 0 => turns
                    .iter()
                    .position(|turn| turn.tier == tier && turn.place > *viewer)
                    .unwrap_or(0),
                _ => 0,
            };
            files.extend(turns.remove(next).files);
            if turns.is_empty() {
                self.titles.remove(&title);
            }
        }
        files
    }
}

/// The files a scan visits, one at a time: those it has nothing to index for
/// first, as the walk listed them -- each costs a stat, and a folder's
/// together open it once -- then the rest in [`BrowseOrder`].
pub(super) struct BrowseQueue<'a> {
    library: &'a Library,
    ready: VecDeque<PathBuf>,
    order: BrowseOrder,
    /// Each played file already looked up, by id: its path beneath this
    /// library's root, or `None` for a file of another library. A path only
    /// moves by a relink, which this scan has made and no other can.
    looked_up: HashMap<Uuid, Option<PathBuf>>,
    viewers: Viewers,
}

impl<'a> BrowseQueue<'a> {
    pub(super) fn new(library: &'a Library, files: Vec<OrderedFile>) -> Self {
        let ready = files
            .iter()
            .filter(|file| file.settled)
            .map(|file| file.path.clone())
            .collect();
        Self {
            library,
            ready,
            order: BrowseOrder::new(&library.root_path, files),
            looked_up: HashMap::new(),
            viewers: Viewers::default(),
        }
    }

    /// The next file to visit. Before each round, asks `service` where the
    /// library's viewers are.
    pub(super) async fn next(&mut self, service: &LocalIndexService) -> Option<PathBuf> {
        if self.ready.is_empty() && !self.order.is_empty() {
            match self.read_viewers(service).await {
                Ok(viewers) => self.viewers = viewers,
                // The order is a convenience and the scan is not: it goes on
                // with what was last known.
                Err(e) => {
                    warn!(library_id = %self.library.id, error = %e, "could not read which shows are being watched; indexing in the order last known");
                }
            }
            self.ready = self.order.next_round(&self.viewers).into();
        }
        self.ready.pop_front()
    }

    async fn read_viewers(&mut self, service: &LocalIndexService) -> Result<Viewers, DbErr> {
        let watched = service.progress_repo.files_of_shows_being_watched().await?;
        for id in watched.keys() {
            if self.looked_up.contains_key(id) {
                continue;
            }
            let path = service
                .file_repo
                .find_by_id(*id)
                .await?
                .filter(|file| file.library_id == self.library.id)
                .map(|file| relative_to(&self.library.root_path, &file.path).to_path_buf());
            self.looked_up.insert(*id, path);
        }
        Ok(Viewers::new(watched.iter().filter_map(|(id, at)| {
            let path = self.looked_up.get(id)?.as_deref()?;
            Some((path, *at))
        })))
    }
}
