pub(crate) fn closed_list<T>(
    row: &rusqlite::Row,
    index: usize,
    label: &str,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<T> {
    let text: String = row.get(index)?;
    parse(&text).ok_or_else(|| outside_closed_list(index, label, &text))
}

pub(crate) fn closed_list_or_null<T>(
    row: &rusqlite::Row,
    index: usize,
    label: &str,
    parse: fn(&str) -> Option<T>,
) -> rusqlite::Result<Option<T>> {
    let Some(text) = row.get::<_, Option<String>>(index)? else {
        return Ok(None);
    };
    parse(&text)
        .map(Some)
        .ok_or_else(|| outside_closed_list(index, label, &text))
}

fn outside_closed_list(index: usize, label: &str, text: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        index,
        rusqlite::types::Type::Text,
        format!("{label} outside the closed list: {text}").into(),
    )
}

#[cfg(test)]
mod tests {
    use prakari_rules::sql_names::sql_names;
    use rusqlite::Connection;

    #[derive(Clone, Copy)]
    enum Light {
        Red,
        Amber,
        Green,
        Odd,
    }

    const ALL: [Light; 4] = [Light::Red, Light::Amber, Light::Green, Light::Odd];

    fn name(light: Light) -> &'static str {
        match light {
            Light::Red => "red",
            Light::Amber => "amber",
            Light::Green => "green",
            Light::Odd => "o'dd",
        }
    }

    fn matching(list: &str, negate: bool) -> Vec<String> {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch("CREATE TABLE lamp (colour TEXT NOT NULL)")
            .unwrap();
        for light in ALL {
            connection
                .execute("INSERT INTO lamp (colour) VALUES (?1)", [name(light)])
                .unwrap();
        }
        let operator = if negate { "NOT IN" } else { "IN" };
        let sql =
            format!("SELECT colour FROM lamp WHERE colour {operator} ({list}) ORDER BY rowid");
        let mut statement = connection.prepare(&sql).unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn the_list_holds_the_kept_names_quoted_in_the_order_of_all() {
        let list = sql_names(
            &ALL,
            |light| matches!(light, Light::Green | Light::Red),
            name,
        );
        assert_eq!(list, "'red', 'green'");
    }

    #[test]
    fn a_name_with_a_quote_is_escaped_so_it_stays_one_value() {
        let list = sql_names(&ALL, |light| matches!(light, Light::Odd), name);
        assert_eq!(list, "'o''dd'");
        assert_eq!(matching(&list, false), ["o'dd"]);
    }

    #[test]
    fn an_empty_set_is_valid_sql_that_matches_nothing_under_in_and_everything_under_not_in() {
        let list = sql_names(&ALL, |_| false, name);
        assert_eq!(list, "''");
        assert_eq!(matching(&list, false), Vec::<String>::new());
        assert_eq!(matching(&list, true), ["red", "amber", "green", "o'dd"]);
    }

    #[test]
    fn a_list_used_in_sql_selects_exactly_the_kept_rows() {
        let list = sql_names(&ALL, |light| !matches!(light, Light::Amber), name);
        assert_eq!(matching(&list, false), ["red", "green", "o'dd"]);
        assert_eq!(matching(&list, true), ["amber"]);
    }
}
