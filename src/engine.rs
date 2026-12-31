//! Where a statement runs.
//!
//! Every query the builder, the models and `Database` send goes through
//! here. It runs on the backend's own sqlx pool (or transaction), with the
//! portable arguments converted to the backend's and the rows mapped back
//! to `AnyRow`, which is what sqlx's own `Any` driver does on the way. So a
//! `DbPool` is one pool against the server, however it was built.

use sqlx::any::{AnyArguments, AnyRow};
use sqlx::{AnyPool, Execute, Transaction};

use crate::Result;

/// The pool statements run on.
#[derive(Clone, Debug)]
pub(crate) enum Engine {
    /// Only when no concrete pool can be built; kept for completeness.
    #[allow(dead_code)]
    Any(AnyPool),
    #[cfg(feature = "postgres")]
    Pg(sqlx::PgPool),
    #[cfg(feature = "mysql")]
    MySql(sqlx::MySqlPool),
    #[cfg(feature = "sqlite")]
    Sqlite(sqlx::SqlitePool),
}

/// An open transaction on one of those pools.
#[derive(Debug)]
pub(crate) enum Tx {
    #[allow(dead_code)]
    Any(Transaction<'static, sqlx::Any>),
    #[cfg(feature = "postgres")]
    Pg(Transaction<'static, sqlx::Postgres>),
    #[cfg(feature = "mysql")]
    MySql(Transaction<'static, sqlx::MySql>),
    #[cfg(feature = "sqlite")]
    Sqlite(Transaction<'static, sqlx::Sqlite>),
}

/// SQL plus portable arguments, ready to run anywhere.
pub(crate) struct Stmt<'q> {
    pub sql: String,
    pub args: Option<AnyArguments<'q>>,
}

impl<'q> Stmt<'q> {
    pub fn plain(sql: impl Into<String>) -> Self {
        Self { sql: sql.into(), args: None }
    }

    pub fn with(sql: impl Into<String>, args: AnyArguments<'q>) -> Self {
        Self { sql: sql.into(), args: Some(args) }
    }

    /// Take a prepared `sqlx::query` apart.
    pub fn from_query(mut query: sqlx::query::Query<'q, sqlx::Any, AnyArguments<'q>>) -> Result<Self> {
        let args = query.take_arguments().map_err(sqlx::Error::Encode)?;
        Ok(Self { sql: query.sql().to_string(), args })
    }
}

/// Run `$stmt` with `$method` on executor `$exec` of database `$db`.
macro_rules! native {
    ($exec:expr, $stmt:expr, $method:ident, $db:ty) => {{
        match &$stmt.args {
            Some(args) => {
                let native: <$db as sqlx::Database>::Arguments<'_> =
                    args.convert_to().map_err(sqlx::Error::Encode)?;
                sqlx::query_with::<$db, _>(&$stmt.sql, native).$method($exec).await?
            }
            None => sqlx::query::<$db>(&$stmt.sql).$method($exec).await?,
        }
    }};
}

macro_rules! on_any {
    ($exec:expr, $stmt:expr, $method:ident) => {{
        match $stmt.args {
            Some(args) => sqlx::query_with(&$stmt.sql, args).$method($exec).await?,
            None => sqlx::query(&$stmt.sql).$method($exec).await?,
        }
    }};
}

fn rows<R>(rows: Vec<R>) -> Result<Vec<AnyRow>>
where
    for<'a> AnyRow: TryFrom<&'a R, Error = sqlx::Error>,
{
    rows.iter().map(AnyRow::try_from).collect()
}

fn row<R>(row: Option<R>) -> Result<Option<AnyRow>>
where
    for<'a> AnyRow: TryFrom<&'a R, Error = sqlx::Error>,
{
    row.as_ref().map(AnyRow::try_from).transpose()
}

/// Expands one operation over every executor kind, pool or transaction.
macro_rules! dispatch {
    ($target:expr, $stmt:expr, $method:ident, $any:expr, $map:expr) => {
        match $target {
            Target::Pool(Engine::Any(p)) => $any(on_any!(p, $stmt, $method)),
            Target::Tx(Tx::Any(t)) => $any(on_any!(&mut **t, $stmt, $method)),
            #[cfg(feature = "postgres")]
            Target::Pool(Engine::Pg(p)) => $map(native!(p, $stmt, $method, sqlx::Postgres)),
            #[cfg(feature = "postgres")]
            Target::Tx(Tx::Pg(t)) => $map(native!(&mut **t, $stmt, $method, sqlx::Postgres)),
            #[cfg(feature = "mysql")]
            Target::Pool(Engine::MySql(p)) => $map(native!(p, $stmt, $method, sqlx::MySql)),
            #[cfg(feature = "mysql")]
            Target::Tx(Tx::MySql(t)) => $map(native!(&mut **t, $stmt, $method, sqlx::MySql)),
            #[cfg(feature = "sqlite")]
            Target::Pool(Engine::Sqlite(p)) => $map(native!(p, $stmt, $method, sqlx::Sqlite)),
            #[cfg(feature = "sqlite")]
            Target::Tx(Tx::Sqlite(t)) => $map(native!(&mut **t, $stmt, $method, sqlx::Sqlite)),
        }
    };
}

/// A pool or a transaction to run on.
pub(crate) enum Target<'e> {
    Pool(&'e Engine),
    Tx(&'e mut Tx),
}

impl Target<'_> {
    pub async fn execute(self, stmt: Stmt<'_>) -> Result<u64> {
        Ok(dispatch!(self, stmt, execute, |r: sqlx::any::AnyQueryResult| r.rows_affected(), |r| affected(r)))
    }

    pub async fn fetch_all(self, stmt: Stmt<'_>) -> Result<Vec<AnyRow>> {
        dispatch!(self, stmt, fetch_all, Ok, rows)
    }

    pub async fn fetch_optional(self, stmt: Stmt<'_>) -> Result<Option<AnyRow>> {
        dispatch!(self, stmt, fetch_optional, Ok, row)
    }
}

/// `rows_affected` on any backend's query result.
fn affected<R: RowsAffected>(r: R) -> u64 {
    r.rows_affected()
}

trait RowsAffected {
    fn rows_affected(&self) -> u64;
}

#[cfg(feature = "postgres")]
impl RowsAffected for sqlx::postgres::PgQueryResult {
    fn rows_affected(&self) -> u64 {
        sqlx::postgres::PgQueryResult::rows_affected(self)
    }
}
#[cfg(feature = "mysql")]
impl RowsAffected for sqlx::mysql::MySqlQueryResult {
    fn rows_affected(&self) -> u64 {
        sqlx::mysql::MySqlQueryResult::rows_affected(self)
    }
}
#[cfg(feature = "sqlite")]
impl RowsAffected for sqlx::sqlite::SqliteQueryResult {
    fn rows_affected(&self) -> u64 {
        sqlx::sqlite::SqliteQueryResult::rows_affected(self)
    }
}

impl Engine {
    pub async fn begin(&self) -> Result<Tx> {
        Ok(match self {
            Engine::Any(p) => Tx::Any(p.begin().await?),
            #[cfg(feature = "postgres")]
            Engine::Pg(p) => Tx::Pg(p.begin().await?),
            #[cfg(feature = "mysql")]
            Engine::MySql(p) => Tx::MySql(p.begin().await?),
            #[cfg(feature = "sqlite")]
            Engine::Sqlite(p) => Tx::Sqlite(p.begin().await?),
        })
    }
}

impl Tx {
    pub async fn commit(self) -> Result<()> {
        match self {
            Tx::Any(t) => t.commit().await,
            #[cfg(feature = "postgres")]
            Tx::Pg(t) => t.commit().await,
            #[cfg(feature = "mysql")]
            Tx::MySql(t) => t.commit().await,
            #[cfg(feature = "sqlite")]
            Tx::Sqlite(t) => t.commit().await,
        }
    }

    pub async fn rollback(self) -> Result<()> {
        match self {
            Tx::Any(t) => t.rollback().await,
            #[cfg(feature = "postgres")]
            Tx::Pg(t) => t.rollback().await,
            #[cfg(feature = "mysql")]
            Tx::MySql(t) => t.rollback().await,
            #[cfg(feature = "sqlite")]
            Tx::Sqlite(t) => t.rollback().await,
        }
    }
}
