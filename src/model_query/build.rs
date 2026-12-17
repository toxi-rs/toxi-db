//! Turning a `ModelQuery` into SQL and its bind list.

use super::ModelQuery;
use crate::filter::NestedFilter;
use crate::util::is_valid_identifier;
use crate::{Filter, FilterGroup, Model, OrmError, OrmResult, QueryValue};

impl<M: Model> ModelQuery<M> {
    pub(crate) fn build_sql(&self, count_only: bool) -> OrmResult<(String, Vec<QueryValue>)> {
        if let Some(err) = self.build_error.as_ref() {
            return Err(err.clone().into_orm_error());
        }

        if !is_valid_identifier(M::table_name()) {
            return Err(OrmError::InvalidIdentifier {
                kind: "table name",
                value: M::table_name().to_string(),
            });
        }

        let select = if count_only {
            "COUNT(*) as count".to_string()
        } else {
            self.select_fields.join(", ")
        };

        let mut sql = format!("SELECT {} FROM {}", select, M::table_name());
        let mut clauses = Vec::new();
        let mut binds = Vec::new();

        if M::has_soft_delete() && !self.include_soft_deleted {
            clauses.push("deleted_at IS NULL".to_string());
        }

        for nested in &self.filters {
            match nested {
                NestedFilter::Simple(filter) => {
                    match filter {
                        Filter::Eq { column, value } => {
                            clauses.push(format!("{column} = ?"));
                            binds.push(value.clone());
                        }
                        Filter::NotEq { column, value } => {
                            clauses.push(format!("{column} != ?"));
                            binds.push(value.clone());
                        }
                        Filter::Gt { column, value } => {
                            clauses.push(format!("{column} > ?"));
                            binds.push(value.clone());
                        }
                        Filter::Gte { column, value } => {
                            clauses.push(format!("{column} >= ?"));
                            binds.push(value.clone());
                        }
                        Filter::Lt { column, value } => {
                            clauses.push(format!("{column} < ?"));
                            binds.push(value.clone());
                        }
                        Filter::Lte { column, value } => {
                            clauses.push(format!("{column} <= ?"));
                            binds.push(value.clone());
                        }
                        Filter::In { column, values } if values.is_empty() => {
                            clauses.push("1 = 0".to_string());
                        }
                        Filter::In { column, values } => {
                            let placeholders = std::iter::repeat_n("?", values.len())
                                .collect::<Vec<_>>()
                                .join(", ");
                            clauses.push(format!("{column} IN ({placeholders})"));
                            for v in values {
                                binds.push(v.clone());
                            }
                        }
                        Filter::Like { column, value } => {
                            clauses.push(format!("{column} LIKE ?"));
                            binds.push(QueryValue::String(value.clone()));
                        }
                        Filter::IsNull { column } => clauses.push(format!("{column} IS NULL")),
                        Filter::IsNotNull { column } => clauses.push(format!("{column} IS NOT NULL")),
                    }
                }
                NestedFilter::Group(FilterGroup::Or(filters)) => {
                    if filters.is_empty() {
                        continue;
                    }
                    let mut or_clauses = Vec::new();
                    for filter in filters {
                        match filter {
                            Filter::Eq { column, value } => {
                                or_clauses.push(format!("{column} = ?"));
                                binds.push(value.clone());
                            }
                            Filter::NotEq { column, value } => {
                                or_clauses.push(format!("{column} != ?"));
                                binds.push(value.clone());
                            }
                            Filter::Gt { column, value } => {
                                or_clauses.push(format!("{column} > ?"));
                                binds.push(value.clone());
                            }
                            Filter::Gte { column, value } => {
                                or_clauses.push(format!("{column} >= ?"));
                                binds.push(value.clone());
                            }
                            Filter::Lt { column, value } => {
                                or_clauses.push(format!("{column} < ?"));
                                binds.push(value.clone());
                            }
                            Filter::Lte { column, value } => {
                                or_clauses.push(format!("{column} <= ?"));
                                binds.push(value.clone());
                            }
                            Filter::In { values, .. } if values.is_empty() => {
                                or_clauses.push("1 = 0".to_string());
                            }
                            Filter::In { column, values } => {
                                let placeholders = std::iter::repeat_n("?", values.len())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                or_clauses.push(format!("{column} IN ({placeholders})"));
                                for v in values {
                                    binds.push(v.clone());
                                }
                            }
                            Filter::Like { column, value } => {
                                or_clauses.push(format!("{column} LIKE ?"));
                                binds.push(QueryValue::String(value.clone()));
                            }
                            Filter::IsNull { column } => or_clauses.push(format!("{column} IS NULL")),
                            Filter::IsNotNull { column } => or_clauses.push(format!("{column} IS NOT NULL")),
                        }
                    }
                    clauses.push(format!("({})", or_clauses.join(" OR ")));
                }
                NestedFilter::Group(FilterGroup::And(filters)) => {
                    for filter in filters {
                        match filter {
                            Filter::Eq { column, value } => {
                                clauses.push(format!("{column} = ?"));
                                binds.push(value.clone());
                            }
                            Filter::NotEq { column, value } => {
                                clauses.push(format!("{column} != ?"));
                                binds.push(value.clone());
                            }
                            Filter::Gt { column, value } => {
                                clauses.push(format!("{column} > ?"));
                                binds.push(value.clone());
                            }
                            Filter::Gte { column, value } => {
                                clauses.push(format!("{column} >= ?"));
                                binds.push(value.clone());
                            }
                            Filter::Lt { column, value } => {
                                clauses.push(format!("{column} < ?"));
                                binds.push(value.clone());
                            }
                            Filter::Lte { column, value } => {
                                clauses.push(format!("{column} <= ?"));
                                binds.push(value.clone());
                            }
                            Filter::In { values, .. } if values.is_empty() => {
                                clauses.push("1 = 0".to_string());
                            }
                            Filter::In { column, values } => {
                                let placeholders = std::iter::repeat_n("?", values.len())
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                clauses.push(format!("{column} IN ({placeholders})"));
                                for v in values {
                                    binds.push(v.clone());
                                }
                            }
                            Filter::Like { column, value } => {
                                clauses.push(format!("{column} LIKE ?"));
                                binds.push(QueryValue::String(value.clone()));
                            }
                            Filter::IsNull { column } => clauses.push(format!("{column} IS NULL")),
                            Filter::IsNotNull { column } => clauses.push(format!("{column} IS NOT NULL")),
                        }
                    }
                }
            }
        }

        if !clauses.is_empty() {
            sql.push_str(&format!(" WHERE {}", clauses.join(" AND ")));
        }

        if !count_only && !self.order_by.is_empty() {
            let order = self
                .order_by
                .iter()
                .map(|(column, direction)| format!("{} {}", column, direction.as_sql()))
                .collect::<Vec<_>>()
                .join(", ");
            sql.push_str(&format!(" ORDER BY {order}"));
        }

        if !count_only {
            if let Some(limit) = self.limit {
                sql.push_str(&format!(" LIMIT {limit}"));
            }
            if let Some(offset) = self.offset {
                sql.push_str(&format!(" OFFSET {offset}"));
            }
        }

        Ok((sql, binds))
    }
}
