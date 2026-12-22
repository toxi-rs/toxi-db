use crate::{is_valid_identifier, Database, Model, Result};
use sqlx::Row;
use std::collections::HashMap;
use std::marker::PhantomData;

/// Represents a one-to-many relationship
pub struct HasMany<P, C> {
    parent_id: i64,
    foreign_key: String,
    _phantom: PhantomData<(P, C)>,
}

impl<P, C> HasMany<P, C>
where
    P: Model,
    C: Model,
{
    pub fn new(parent_id: i64, foreign_key: impl Into<String>) -> Self {
        Self {
            parent_id,
            foreign_key: foreign_key.into(),
            _phantom: PhantomData,
        }
    }

    /// Fetch all related records
    pub async fn get(&self, db: &impl Database) -> Result<Vec<C>> {
        if !is_valid_identifier(&self.foreign_key) {
            return Err(sqlx::Error::Protocol(
                format!("invalid foreign key identifier `{}`", self.foreign_key),
            ));
        }

        let query = format!(
            "SELECT * FROM {} WHERE {} = ?",
            crate::util::checked_table::<C>()?,
            self.foreign_key,
        );
        let query = crate::dialect::translate(&query, db.db_type()).into_owned();
        #[allow(deprecated)]
        let rows = db
            .fetch_all(sqlx::query(&query).bind(self.parent_id))
            .await?;

        let mut models = Vec::new();
        for row in rows {
            models.push(C::from_row(&row)?);
        }
        Ok(models)
    }

    /// Eager-load related rows for many parent ids in one query.
    pub async fn eager_load(
        db: &impl Database,
        parent_ids: &[i64],
        foreign_key: impl AsRef<str>,
    ) -> Result<HashMap<i64, Vec<C>>> {
        let foreign_key = foreign_key.as_ref();
        if !is_valid_identifier(foreign_key) {
            return Err(sqlx::Error::Protocol(
                format!("invalid foreign key identifier `{foreign_key}`"),
            ));
        }

        if parent_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let placeholders = std::iter::repeat_n("?", parent_ids.len())
            .collect::<Vec<_>>()
            .join(", ");

        let query = format!(
            "SELECT * FROM {} WHERE {} IN ({})",
            crate::util::checked_table::<C>()?,
            foreign_key,
            placeholders
        );

        let query = crate::dialect::translate(&query, db.db_type()).into_owned();
        let mut sql_query = sqlx::query(&query);
        for parent_id in parent_ids {
            sql_query = sql_query.bind(*parent_id);
        }

        #[allow(deprecated)]
        let rows = db.fetch_all(sql_query).await?;
        let mut grouped = HashMap::<i64, Vec<C>>::new();
        for parent_id in parent_ids {
            grouped.insert(*parent_id, Vec::new());
        }

        for row in rows {
            let fk_value: i64 = row.try_get(foreign_key)?;
            let child = C::from_row(&row)?;
            grouped.entry(fk_value).or_default().push(child);
        }

        Ok(grouped)
    }
}

/// Represents a one-to-one relationship (owned)
pub struct HasOne<P, C> {
    parent_id: i64,
    foreign_key: String,
    _phantom: PhantomData<(P, C)>,
}

impl<P, C> HasOne<P, C>
where
    P: Model,
    C: Model,
{
    pub fn new(parent_id: i64, foreign_key: impl Into<String>) -> Self {
        Self {
            parent_id,
            foreign_key: foreign_key.into(),
            _phantom: PhantomData,
        }
    }

    /// Fetch the related record
    pub async fn get(&self, db: &impl Database) -> Result<Option<C>> {
        if !is_valid_identifier(&self.foreign_key) {
            return Err(sqlx::Error::Protocol(
                format!("invalid foreign key identifier `{}`", self.foreign_key),
            ));
        }

        let query = format!(
            "SELECT * FROM {} WHERE {} = ?",
            crate::util::checked_table::<C>()?,
            self.foreign_key,
        );
        let query = crate::dialect::translate(&query, db.db_type()).into_owned();
        #[allow(deprecated)]
        let row = db
            .fetch_one(sqlx::query(&query).bind(self.parent_id))
            .await?;

        match row {
            Some(row) => Ok(Some(C::from_row(&row)?)),
            None => Ok(None),
        }
    }

    /// Eager-load one related row per parent id.
    pub async fn eager_load(
        db: &impl Database,
        parent_ids: &[i64],
        foreign_key: impl AsRef<str>,
    ) -> Result<HashMap<i64, Option<C>>> {
        let foreign_key = foreign_key.as_ref();
        if !is_valid_identifier(foreign_key) {
            return Err(sqlx::Error::Protocol(
                format!("invalid foreign key identifier `{foreign_key}`"),
            ));
        }

        if parent_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let placeholders = std::iter::repeat_n("?", parent_ids.len())
            .collect::<Vec<_>>()
            .join(", ");

        let query = format!(
            "SELECT * FROM {} WHERE {} IN ({})",
            crate::util::checked_table::<C>()?,
            foreign_key,
            placeholders
        );

        let query = crate::dialect::translate(&query, db.db_type()).into_owned();
        let mut sql_query = sqlx::query(&query);
        for parent_id in parent_ids {
            sql_query = sql_query.bind(*parent_id);
        }

        #[allow(deprecated)]
        let rows = db.fetch_all(sql_query).await?;
        let mut grouped = group_one::<C>(parent_ids);

        for row in rows {
            let fk_value: i64 = row.try_get(foreign_key)?;
            let child = C::from_row(&row)?;
            place_one(&mut grouped, fk_value, child);
        }

        Ok(grouped)
    }
}

/// Every parent starts with nothing against its name, so a parent with no
/// child still appears in the map.
fn group_one<C>(parent_ids: &[i64]) -> HashMap<i64, Option<C>> {
    parent_ids.iter().map(|id| (*id, None)).collect()
}

/// Put a child against its parent.
///
/// The slot is already there and holding `None`, so this has to overwrite
/// it rather than insert. A relation that is one to one keeps the first
/// row it is given and ignores any others.
fn place_one<C>(grouped: &mut HashMap<i64, Option<C>>, parent_id: i64, child: C) {
    if let Some(slot) = grouped.get_mut(&parent_id) {
        if slot.is_none() {
            *slot = Some(child);
        }
    }
}

/// Represents a belongs-to relationship (inverse of HasMany/HasOne)
pub struct BelongsTo<C, P> {
    foreign_key_value: i64,
    _phantom: PhantomData<(C, P)>,
}

impl<C, P> BelongsTo<C, P>
where
    C: Model,
    P: Model,
{
    pub fn new(foreign_key_value: i64) -> Self {
        Self {
            foreign_key_value,
            _phantom: PhantomData,
        }
    }

    /// Fetch the parent record
    pub async fn get(&self, db: &impl Database) -> Result<Option<P>> {
        P::find(db, self.foreign_key_value).await
    }

    /// Eager-load parent records for many child records in one query.
    /// Returns a HashMap keyed by the foreign key value (child's parent_id).
    pub async fn eager_load(
        db: &impl Database,
        foreign_key_values: &[i64],
    ) -> Result<HashMap<i64, Option<P>>> {
        if foreign_key_values.is_empty() {
            return Ok(HashMap::new());
        }

        let placeholders = std::iter::repeat_n("?", foreign_key_values.len())
            .collect::<Vec<_>>()
            .join(", ");

        let query = format!(
            "SELECT * FROM {} WHERE id IN ({})",
            crate::util::checked_table::<P>()?,
            placeholders
        );

        let query = crate::dialect::translate(&query, db.db_type()).into_owned();
        let mut sql_query = sqlx::query(&query);
        for fk_value in foreign_key_values {
            sql_query = sql_query.bind(*fk_value);
        }

        #[allow(deprecated)]
        let rows = db.fetch_all(sql_query).await?;
        let mut grouped = HashMap::<i64, Option<P>>::new();

        // Initialize all keys with None
        for fk_value in foreign_key_values {
            grouped.insert(*fk_value, None);
        }

        // Fill in found parents
        for row in rows {
            let id_value: i64 = row.try_get("id")?;
            let parent = P::from_row(&row)?;
            grouped.insert(id_value, Some(parent));
        }

        Ok(grouped)
    }
}

#[cfg(test)]
mod one_to_one {
    use super::{group_one, place_one};

    /// The parent slots are seeded with `None`, so placing a child has to
    /// overwrite. Leaving them seeded gave every parent `None` however
    /// many rows came back.
    #[test]
    fn a_matched_child_reaches_its_parent() {
        let mut grouped = group_one::<&str>(&[1, 2, 3]);
        place_one(&mut grouped, 2, "profile for two");

        assert_eq!(grouped[&2], Some("profile for two"));
        assert_eq!(grouped[&1], None);
        assert_eq!(grouped[&3], None);
    }

    /// One to one: the first row wins and the rest are ignored.
    #[test]
    fn a_second_row_for_the_same_parent_is_ignored() {
        let mut grouped = group_one::<&str>(&[1]);
        place_one(&mut grouped, 1, "first");
        place_one(&mut grouped, 1, "second");

        assert_eq!(grouped[&1], Some("first"));
    }

    #[test]
    fn a_child_whose_parent_was_not_asked_for_is_dropped() {
        let mut grouped = group_one::<&str>(&[1, 2]);
        place_one(&mut grouped, 99, "orphan");

        assert_eq!(grouped.len(), 2);
        assert!(!grouped.contains_key(&99));
    }

    #[test]
    fn every_parent_appears_even_with_no_children() {
        let grouped = group_one::<&str>(&[4, 5, 6]);
        assert_eq!(grouped.len(), 3);
        assert!(grouped.values().all(|v| v.is_none()));
    }
}
