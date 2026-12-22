//! Central instance categories: the SQL source's filter, refreshed by the reporter.
//! Empty means every category.
//!
//! `agent.conf` CATEGORIES seeds the holder; after the first successful `FetchConfig`
//! the server value is authoritative.

use crate::pb::Category;
use std::sync::{Arc, RwLock};

/// The latest effective categories, written by the reporter and read by the SQL source.
#[derive(Clone, Default)]
pub struct SharedCategories(Arc<RwLock<Vec<Category>>>);

impl std::fmt::Debug for SharedCategories {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedCategories")
            .field("categories", &self.get())
            .finish()
    }
}

impl SharedCategories {
    /// Holder seeded with the local (`agent.conf` CATEGORIES) value.
    pub fn new(categories: Vec<Category>) -> Self {
        Self(Arc::new(RwLock::new(categories)))
    }

    pub fn get(&self) -> Vec<Category> {
        match self.0.read() {
            Ok(categories) => categories.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Records the categories received from the control plane; true when they differ
    /// from the previous set.
    pub fn set(&self, categories: Vec<Category>) -> bool {
        let mut guard = match self.0.write() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let changed = *guard != categories;
        *guard = categories;
        changed
    }
}

/// Categories of an `AuditConfig`: unknown enum values and `CATEGORY_UNSPECIFIED` are
/// dropped (the zero value is not a selection). An empty result means all categories.
pub fn from_proto(values: &[i32]) -> Vec<Category> {
    values
        .iter()
        .filter_map(|value| Category::try_from(*value).ok())
        .filter(|category| *category != Category::Unspecified)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn local_value_is_initial_and_the_server_replaces_it() {
        let shared = SharedCategories::new(vec![Category::Login]);
        assert_eq!(shared.get(), vec![Category::Login]);
        assert!(shared.set(vec![Category::Ddl, Category::Dml]));
        assert_eq!(shared.get(), vec![Category::Ddl, Category::Dml]);
        // A repeat is not a change.
        assert!(!shared.set(vec![Category::Ddl, Category::Dml]));
    }

    #[test]
    fn empty_list_means_all_categories() {
        let shared = SharedCategories::new(vec![Category::Admin]);
        assert!(shared.set(Vec::new()));
        assert!(shared.get().is_empty());
        for category in [
            Category::Login,
            Category::Ddl,
            Category::Dml,
            Category::Permission,
            Category::Admin,
        ] {
            assert!(crate::sqlserver_map::category_selected(
                &shared.get(),
                category
            ));
        }
    }

    #[test]
    fn proto_values_keep_known_categories_and_drop_unknown_and_unspecified() {
        assert_eq!(
            from_proto(&[
                Category::Login as i32,
                Category::Dml as i32,
                Category::Unspecified as i32,
                99,
            ]),
            vec![Category::Login, Category::Dml]
        );
        assert!(from_proto(&[]).is_empty());
        assert!(from_proto(&[Category::Unspecified as i32]).is_empty());
    }

    #[test]
    fn concurrent_readers_and_writers_do_not_deadlock_or_lose_the_last_write() {
        let shared = SharedCategories::new(vec![Category::Login]);
        let barrier = Arc::new(Barrier::new(5));
        let mut writers = Vec::new();
        for i in 0..4 {
            let shared = shared.clone();
            let barrier = barrier.clone();
            writers.push(std::thread::spawn(move || {
                barrier.wait();
                for n in 0..1000 {
                    let list = if (i + n) % 2 == 0 {
                        vec![Category::Ddl]
                    } else {
                        vec![Category::Dml]
                    };
                    shared.set(list);
                    assert!(!shared.get().is_empty());
                }
            }));
        }
        barrier.wait();
        for writer in writers {
            writer.join().unwrap();
        }
        // Every write is a whole replacement: the value is exactly one of them.
        let last = shared.get();
        assert!(
            last == vec![Category::Ddl] || last == vec![Category::Dml],
            "{last:?}"
        );
        // A final write is visible to the next reader.
        shared.set(vec![Category::Permission]);
        assert_eq!(shared.get(), vec![Category::Permission]);
    }
}
