//! Read-only reconciliation after completion of a move but before the UI's
//! independent pin update reached disk. Never retry a filesystem operation here.
use super::*;
use journal::Journal;
use std::collections::BTreeMap;

const PATH_LIMIT: usize = 16 * 1024 * 1024;
const TOO_MANY: &str = "可修复项目过多，请缩小本次授权目录范围";

// A path alone can be reused. A file ID alone persists across same-volume
// renames. Match both at *every* hop, including the two sides of a copy.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Location {
    path: PathBuf,
    id: String,
}
#[derive(PartialEq, Eq)]
struct Link {
    next: Location,
    present: bool,
}
type Moves = BTreeMap<Location, Option<Link>>;

fn verified(log: &Journal, grants: &[Grant], item: &Item, expected: Identity) -> Option<Link> {
    // A revoked grant, absent volume, replaced directory, ambiguous hard link
    // or unavailable identity disqualifies this item only. A damaged journal
    // is handled separately and rejects the entire repair.
    let src = parent(grants, &item.source).ok()?;
    let dst = parent(grants, &item.target).ok()?;
    if src.id() != item.source_dir
        || dst.id() != item.target_dir
        || (src.volume != dst.volume) != item.cross_volume
        || src.ids.contains(&log.dir.id())
        || dst.ids.contains(&log.dir.id())
    {
        return None;
    }
    if src.exists(name(&item.source)).ok()? {
        return None;
    }
    let present = dst.exists(name(&item.target)).ok()?;
    if present {
        let target = dst.file(name(&item.target), Mode::Metadata).ok()?;
        if native::identity(&target).ok()? != expected {
            return None;
        }
    }
    Some(Link {
        next: Location {
            path: item.target.clone(),
            id: expected.index_id(),
        },
        present,
    })
}

// Journals have random IDs and enumeration order carries no chronology.
// Cache the endpoint for every visited node. A provisional None breaks
// loops, so long or cyclic histories never recurse or chase the same tail.
fn resolve(moves: &Moves) -> Result<Vec<Relocation>> {
    use std::collections::btree_map::Entry;
    let mut resolved: BTreeMap<&Location, Option<&Location>> = BTreeMap::new();
    let mut trail = Vec::new();
    let mut results = Vec::new();
    let mut path_bytes = 0;
    for start in moves.keys() {
        let mut current = start;
        let end = loop {
            match resolved.entry(current) {
                Entry::Occupied(e) => break *e.get(),
                Entry::Vacant(e) => {
                    e.insert(None);
                }
            }
            trail.push(current);
            let Some(Some(link)) = moves.get(current) else {
                break None;
            };
            if link.present {
                break Some(&link.next);
            }
            current = &link.next;
        };
        for node in trail.drain(..) {
            resolved.insert(node, end);
        }
        if let Some(final_file) = end {
            path_bytes += start.path.as_os_str().len() + final_file.path.as_os_str().len();
            if path_bytes > PATH_LIMIT {
                return Err(TOO_MANY.into());
            }
            results.push(Relocation {
                source: start.path.clone(),
                old_id: start.id.clone(),
                target: final_file.path.clone(),
                new_id: final_file.id.clone(),
            });
        }
    }
    Ok(results)
}

/// Local pin repair only, after an explicit user request. Checks authenticated
/// completion receipts against both current grants and the target's file ID.
/// Neither the source nor the target is opened for data access. The caller must
/// still match a pin by its exact original path AND identity before updating it.
pub fn completed_relocations(log_dir: &Path, grants: &[Grant]) -> Result<Vec<Relocation>> {
    let Some(log) = Journal::read_only(log_dir)? else {
        return Ok(Vec::new());
    };
    let mut moves = Moves::new();
    let mut path_bytes = 0;
    log.completed(log_dir, |item, expected| {
        if let Some(link) = verified(&log, grants, item, expected) {
            path_bytes += item.source.as_os_str().len() + item.target.as_os_str().len();
            if path_bytes > PATH_LIMIT || moves.len() >= 40_000 {
                return Err(TOO_MANY.into());
            }
            let start = Location {
                path: item.source.clone(),
                id: item.stamp.id.index_id(),
            };
            moves
                .entry(start)
                .and_modify(|prior| {
                    if prior.as_ref() != Some(&link) {
                        *prior = None;
                    }
                })
                .or_insert(Some(link));
        }
        Ok(())
    })?;
    resolve(&moves)
}

#[test]
fn long_chains_are_order_independent_and_never_follow_cycles_or_branches() {
    fn location(i: usize) -> Location {
        Location {
            path: PathBuf::from(format!("{i:05}.txt")),
            id: "file".into(),
        }
    }
    let mut moves = Moves::new();
    for i in (0..10_000).rev() {
        moves.insert(
            location(i),
            Some(Link {
                next: location(i + 1),
                present: i == 9999,
            }),
        );
    }
    let result = resolve(&moves).unwrap();
    assert_eq!(result.len(), moves.len());
    assert!(result.iter().all(|r| r.target == location(10_000).path));
    moves.insert(
        location(9999),
        Some(Link {
            next: location(42),
            present: false,
        }),
    );
    assert!(resolve(&moves).unwrap().is_empty());
    moves.insert(location(9999), None);
    assert!(resolve(&moves).unwrap().is_empty());
}
