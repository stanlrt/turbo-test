use super::*;

fn send_with(request: Json, blobs: Blobs) -> (Json, Blobs) {
    let (response, blobs) = call(&request.to_string(), blobs, None);
    (serde_json::from_str(&response).unwrap(), blobs)
}

fn send(request: Json) -> Json {
    send_with(request, Blobs::new()).0
}

fn open_memory() -> u64 {
    open_with(json!({}))
}

fn open_with(options: Json) -> u64 {
    let mut request = json!({"op": "open", "location": ":memory:", "foreignKeys": true});
    for (key, value) in options.as_object().unwrap() {
        request[key] = value.clone();
    }
    send(request)["ok"].as_u64().unwrap()
}

fn exec_ok(id: u64, sql: &str) {
    let reply = send(json!({"op": "exec", "id": id, "sql": sql}));
    assert_eq!(reply, json!({"ok": null}), "{sql}");
}

fn real(value: &str) -> Json {
    json!({"real": value})
}

fn prepared(id: u64, sql: &str) -> Json {
    send(json!({"op": "prepare", "id": id, "sql": sql}))
}

fn statement(op: &str, id: u64, sql: &str, extra: Json) -> Json {
    let prepared = prepared(id, sql);
    match prepared.get("ok") {
        Some(statement) => execute(op, statement, extra),
        None => prepared,
    }
}

fn execute(op: &str, statement: &Json, extra: Json) -> Json {
    let mut request = json!({"op": op, "statement": statement, "bare": true});
    for (key, value) in extra.as_object().unwrap() {
        request[key] = value.clone();
    }
    send(request)
}

fn error_of(reply: &Json) -> (&str, &str, &str) {
    let error = &reply["error"];
    (
        error["type"].as_str().unwrap(),
        error["code"].as_str().unwrap(),
        error["message"].as_str().unwrap(),
    )
}

#[test]
fn rows_round_trip_with_column_names_and_every_value_type() {
    let id = open_memory();
    exec_ok(
        id,
        "CREATE TABLE t(a INTEGER PRIMARY KEY, b TEXT, c BLOB, d REAL)",
    );
    let inserted = statement(
        "run",
        id,
        "INSERT INTO t VALUES (?, ?, ?, ?)",
        json!({"positional": [real("1"), "héllo", null, real("1.5")]}),
    );
    assert_eq!(inserted["ok"]["changes"], "1");
    assert_eq!(inserted["ok"]["rowid"], "1");
    let all = statement("all", id, "SELECT * FROM t", json!({}));
    assert_eq!(all["ok"]["columns"], json!(["a", "b", "c", "d"]));
    assert_eq!(all["ok"]["rows"], json!([[1, "héllo", null, 1.5]]));
}

#[test]
fn blobs_go_beside_the_request_and_the_response() {
    let id = open_memory();
    let select = prepared(id, "SELECT ? a, 'x' b, ? c, NULL d, ? e")["ok"].clone();
    let sent = vec![vec![1, 0, 255], vec![]];
    let request = json!({
        "op": "get", "statement": select, "positional": [{"blob": 1}, {"blob": 0}, {"blob": 0}],
    });
    let (reply, found) = send_with(request, sent);
    let row = json!([[{"blob": 0}, "x", {"blob": 1}, null, {"blob": 2}]]);
    assert_eq!(reply["ok"]["rows"], row);
    assert_eq!(found, [vec![], vec![1, 0, 255], vec![1, 0, 255]]);
}

#[test]
fn non_finite_reals_survive() {
    let id = open_memory();
    let values = json!({"positional": [real("Infinity"), real("-Infinity")]});
    let reply = statement("get", id, "SELECT ? a, ? b", values);
    assert_eq!(
        reply["ok"]["rows"],
        json!([[{"real": "Infinity"}, {"real": "-Infinity"}]])
    );
}

#[test]
fn numbers_are_bound_as_reals_and_nan_becomes_null() {
    let id = open_memory();
    let typed = statement(
        "get",
        id,
        "SELECT typeof(?)",
        json!({"positional": [real("1")]}),
    );
    assert_eq!(typed["ok"]["rows"], json!([["real"]]));
    let nan = statement(
        "get",
        id,
        "SELECT ? + 0",
        json!({"positional": [real("NaN")]}),
    );
    assert_eq!(nan["ok"]["rows"], json!([[null]]));
}

#[test]
fn integers_beyond_two_to_the_53_need_big_ints() {
    let id = open_memory();
    let sql = "SELECT 9007199254740993 AS big";
    let plain = statement("get", id, sql, json!({}));
    assert_eq!(
        error_of(&plain),
        (
            "RangeError",
            "ERR_OUT_OF_RANGE",
            "Value is too large to be represented as a JavaScript number: 9007199254740993"
        )
    );
    let wide = statement("get", id, sql, json!({"bigints": true}));
    assert_eq!(wide["ok"]["rows"], json!([[{"int": "9007199254740993"}]]));
    let small = statement("get", id, "SELECT 7", json!({"bigints": true}));
    assert_eq!(small["ok"]["rows"], json!([[{"int": "7"}]]));
    let negative = statement("get", id, "SELECT -9007199254740993", json!({}));
    assert_eq!(error_of(&negative).1, "ERR_OUT_OF_RANGE");
    let edge = statement("get", id, "SELECT 9007199254740991", json!({}));
    assert_eq!(edge["ok"]["rows"], json!([[9007199254740991_i64]]));
}

#[test]
fn big_int_parameters_bind_exactly_and_reject_overflow() {
    let id = open_memory();
    let max = statement(
        "get",
        id,
        "SELECT ?",
        json!({"positional": [{"int": "9223372036854775807"}], "bigints": true}),
    );
    assert_eq!(max["ok"]["rows"], json!([[{"int": "9223372036854775807"}]]));
    let over = statement(
        "get",
        id,
        "SELECT ?",
        json!({"positional": [{"int": "9223372036854775808"}]}),
    );
    assert_eq!(
        error_of(&over),
        (
            "TypeError",
            "ERR_INVALID_ARG_VALUE",
            "BigInt value is too large to bind."
        )
    );
}

#[test]
fn unbindable_values_name_their_parameter() {
    let id = open_memory();
    for value in [
        json!(true),
        json!(1.5),
        json!([1]),
        json!({"nope": "x"}),
        json!({}),
    ] {
        let reply = statement(
            "run",
            id,
            "SELECT ?, ?",
            json!({"positional": [null, value]}),
        );
        assert_eq!(
            error_of(&reply),
            (
                "TypeError",
                "ERR_INVALID_ARG_TYPE",
                "Provided value cannot be bound to SQLite parameter 2."
            )
        );
    }
    let bad_real = statement("run", id, "SELECT ?", json!({"positional": [real("abc")]}));
    assert_eq!(error_of(&bad_real).1, "ERR_INVALID_ARG_TYPE");
    let bad_blob = statement("run", id, "SELECT ?", json!({"positional": [{"blob": 0}]}));
    assert_eq!(error_of(&bad_blob).1, "ERR_INVALID_ARG_TYPE");
}

#[test]
fn named_parameters_bind_with_any_prefix_and_bare() {
    let id = open_memory();
    let sql = "SELECT :a AS a, @b AS b, $c AS c";
    let prefixed = statement(
        "get",
        id,
        sql,
        json!({"named": [[":a", real("1")], ["@b", "two"], ["$c", null]]}),
    );
    assert_eq!(prefixed["ok"]["rows"], json!([[1.0, "two", null]]));
    let bare = statement(
        "get",
        id,
        sql,
        json!({"named": [["a", real("1")], ["b", "two"], ["c", "three"]]}),
    );
    assert_eq!(bare["ok"]["rows"], json!([[1.0, "two", "three"]]));
    let strict = statement(
        "get",
        id,
        sql,
        json!({"named": [["a", real("1")]], "bare": false}),
    );
    assert_eq!(
        error_of(&strict),
        ("Error", "ERR_INVALID_STATE", "Unknown named parameter 'a'")
    );
}

#[test]
fn unknown_named_parameters_throw_unless_allowed() {
    let id = open_memory();
    let named = json!({"named": [[":a", real("1")], ["zzz", real("2")]]});
    let refused = statement("get", id, "SELECT :a", named.clone());
    assert_eq!(error_of(&refused).2, "Unknown named parameter 'zzz'");
    let mut allowed = named;
    allowed["unknown"] = json!(true);
    let reply = statement("get", id, "SELECT :a", allowed);
    assert_eq!(reply["ok"]["rows"], json!([[1.0]]));
}

#[test]
fn ambiguous_bare_names_are_refused_once() {
    let id = open_memory();
    let select = prepared(id, "SELECT $k, @k")["ok"].clone();
    let reply = execute("get", &select, json!({"named": [["k", real("1")]]}));
    assert_eq!(
        error_of(&reply).2,
        "Cannot create bare named parameter 'k' because of conflicting names '$k' and '@k'."
    );
    let exact = execute(
        "get",
        &select,
        json!({"named": [["$k", real("1")], ["@k", real("2")]]}),
    );
    assert_eq!(exact["ok"]["rows"], json!([[1.0, 2.0]]));
}

#[test]
fn positional_values_skip_named_parameters() {
    let id = open_memory();
    let reply = statement(
        "get",
        id,
        "SELECT ? AS a, :n AS n, ? AS b",
        json!({"named": [[":n", "named"]], "positional": ["first", "second"]}),
    );
    assert_eq!(reply["ok"]["rows"], json!([["first", "named", "second"]]));
}

#[test]
fn numbered_parameters_are_positional() {
    let id = open_memory();
    let reply = statement(
        "get",
        id,
        "SELECT ?2 AS b, ?1 AS a, ? AS c",
        json!({"positional": ["a", "b", "c"]}),
    );
    assert_eq!(reply["ok"]["rows"], json!([["b", "a", "c"]]));
}

#[test]
fn too_many_positional_values_are_a_sqlite_range_error() {
    let id = open_memory();
    let reply = statement("run", id, "SELECT ?", json!({"positional": ["a", "b"]}));
    let error = &reply["error"];
    assert_eq!(error["code"], "ERR_SQLITE_ERROR");
    assert_eq!(error["message"], "column index out of range");
    assert_eq!(error["errcode"], 25);
    assert_eq!(error["errstr"], "column index out of range");
}

#[test]
fn missing_values_bind_null() {
    let id = open_memory();
    let reply = statement("get", id, "SELECT ?, :n", json!({}));
    assert_eq!(reply["ok"]["rows"], json!([[null, null]]));
}

#[test]
fn constraint_failures_carry_the_extended_code() {
    let id = open_memory();
    exec_ok(id, "CREATE TABLE u(k TEXT UNIQUE)");
    let insert = "INSERT INTO u VALUES ('x')";
    assert_eq!(
        statement("run", id, insert, json!({}))["ok"]["changes"],
        "1"
    );
    let again = statement("run", id, insert, json!({}));
    assert_eq!(
        again["error"],
        json!({
            "type": "Error",
            "code": "ERR_SQLITE_ERROR",
            "message": "UNIQUE constraint failed: u.k",
            "errcode": 2067,
            "errstr": "constraint failed",
        })
    );
}

#[test]
fn syntax_errors_come_from_exec_and_prepare() {
    let id = open_memory();
    let exec = send(json!({"op": "exec", "id": id, "sql": "selec 1"}));
    assert_eq!(exec["error"]["message"], "near \"selec\": syntax error");
    assert_eq!(exec["error"]["errcode"], 1);
    assert_eq!(exec["error"]["errstr"], "SQL logic error");
    let prepare = send(json!({"op": "prepare", "id": id, "sql": "selec 1"}));
    assert_eq!(prepare["error"]["code"], "ERR_SQLITE_ERROR");
}

#[test]
fn the_expanded_sql_has_the_bound_values() {
    let id = open_memory();
    let select = prepared(id, "SELECT ? a, :n b")["ok"].clone();
    let expanded = || execute("expanded", &select, json!({}))["ok"].clone();
    assert_eq!(expanded(), "SELECT NULL a, NULL b");
    execute(
        "get",
        &select,
        json!({"positional": ["x"], "named": [[":n", real("2")]]}),
    );
    assert_eq!(expanded(), "SELECT 'x' a, 2.0 b");
}

#[test]
fn run_reports_changes_and_the_last_row_id() {
    let id = open_memory();
    exec_ok(id, "CREATE TABLE r(a); INSERT INTO r VALUES (1), (2), (3)");
    let update = statement("run", id, "UPDATE r SET a = a + 1 WHERE a > 1", json!({}));
    assert_eq!(update["ok"]["changes"], "2");
    assert_eq!(update["ok"]["rowid"], "3");
    let select = statement("run", id, "SELECT * FROM r", json!({}));
    assert_eq!(select["ok"].get("rows"), None, "run keeps no rows");
    assert_eq!(select["ok"]["changes"], "2", "a SELECT leaves the counters");
}

#[test]
fn get_stops_at_the_first_row_and_all_reads_every_row() {
    let id = open_memory();
    let sql = "SELECT 1 AS n UNION ALL SELECT 2 UNION ALL SELECT 3";
    let first = statement("get", id, sql, json!({}));
    assert_eq!(first["ok"]["rows"], json!([[1]]));
    let every = statement("all", id, sql, json!({}));
    assert_eq!(every["ok"]["rows"], json!([[1], [2], [3]]));
    let none = statement("get", id, "SELECT 1 WHERE 0", json!({}));
    assert_eq!(none["ok"]["rows"], json!([]));
    assert_eq!(none["ok"]["columns"], json!(["1"]));
}

#[test]
fn text_with_invalid_utf8_is_read_lossily() {
    let id = open_memory();
    let reply = statement("get", id, "SELECT CAST(x'ff41' AS TEXT)", json!({}));
    assert_eq!(reply["ok"]["rows"], json!([["\u{fffd}A"]]));
}

#[test]
fn execution_errors_surface_while_stepping() {
    let id = open_memory();
    let reply = statement("all", id, "SELECT abs(-9223372036854775807 - 1)", json!({}));
    assert_eq!(reply["error"]["message"], "integer overflow");
}

#[test]
fn foreign_keys_follow_the_option() {
    let schema = "CREATE TABLE p(id INTEGER PRIMARY KEY); \
                  CREATE TABLE c(p REFERENCES p(id)); INSERT INTO c VALUES (9)";
    let enforced = open_memory();
    let refused = send(json!({"op": "exec", "id": enforced, "sql": schema}));
    assert_eq!(refused["error"]["message"], "FOREIGN KEY constraint failed");
    let relaxed = open_with(json!({"foreignKeys": false}));
    exec_ok(relaxed, schema);
}

#[test]
fn double_quoted_strings_follow_the_option() {
    let strict = open_memory();
    let refused = statement("get", strict, "SELECT \"word\"", json!({}));
    assert!(refused["error"]["message"]
        .as_str()
        .unwrap()
        .contains("no such column"));
    let lenient = open_with(json!({"doubleQuotes": true}));
    let accepted = statement("get", lenient, "SELECT \"word\"", json!({}));
    assert_eq!(accepted["ok"]["rows"], json!([["word"]]));
}

#[test]
fn transactions_are_visible() {
    let id = open_memory();
    let state = || send(json!({"op": "transaction", "id": id}))["ok"].clone();
    assert_eq!(state(), json!(false));
    exec_ok(id, "BEGIN");
    assert_eq!(state(), json!(true));
    exec_ok(id, "COMMIT");
    assert_eq!(state(), json!(false));
}

#[test]
fn columns_describe_origin_and_declared_type() {
    let id = open_memory();
    exec_ok(id, "CREATE TABLE cols(a INTEGER, b TEXT)");
    let sql = "SELECT a, b AS x, 1 + 1 AS y FROM cols";
    let reply = statement("columns", id, sql, json!({}));
    assert_eq!(
        reply["ok"],
        json!([
            {"column": "a", "database": "main", "name": "a", "table": "cols", "type": "INTEGER"},
            {"column": "b", "database": "main", "name": "x", "table": "cols", "type": "TEXT"},
            {"column": null, "database": null, "name": "y", "table": null, "type": null},
        ])
    );
}

#[test]
fn files_persist_across_connections_and_read_only_refuses_writes() {
    let path = std::env::temp_dir().join(format!("tt-sqlite-{}.db", std::process::id()));
    let location = path.to_str().unwrap();
    let writer = open_with(json!({"location": location}));
    exec_ok(writer, "CREATE TABLE f(a); INSERT INTO f VALUES (42)");
    assert_eq!(send(json!({"op": "close", "id": writer}))["ok"], Json::Null);
    let reader = open_with(json!({"location": location, "readOnly": true}));
    let read = statement("get", reader, "SELECT a FROM f", json!({}));
    assert_eq!(read["ok"]["rows"], json!([[42]]));
    let write = send(json!({"op": "exec", "id": reader, "sql": "INSERT INTO f VALUES (1)"}));
    assert_eq!(
        write["error"]["message"],
        "attempt to write a readonly database"
    );
    assert_eq!(write["error"]["errcode"], 8);
    assert_eq!(send(json!({"op": "close", "id": reader}))["ok"], Json::Null);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn opening_a_missing_file_read_only_fails() {
    let reply = send(json!({
        "op": "open", "location": "/nonexistent-dir/none.db", "readOnly": true
    }));
    assert_eq!(reply["error"]["message"], "unable to open database file");
    assert_eq!(reply["error"]["errcode"], 14);
}

#[test]
fn a_busy_timeout_applies_only_when_asked_for() {
    let path = std::env::temp_dir().join(format!("tt-sqlite-busy-{}.db", std::process::id()));
    let location = path.to_str().unwrap();
    let holder = open_with(json!({"location": location}));
    exec_ok(holder, "CREATE TABLE b(a); BEGIN EXCLUSIVE");
    let waiter = open_with(json!({"location": location, "timeout": 1}));
    let blocked = send(json!({"op": "exec", "id": waiter, "sql": "SELECT * FROM b"}));
    assert_eq!(blocked["error"]["message"], "database is locked");
    assert_eq!(blocked["error"]["errcode"], 5);
    for id in [waiter, holder] {
        assert_eq!(send(json!({"op": "close", "id": id}))["ok"], Json::Null);
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn closed_and_unknown_databases_are_invalid_state() {
    let id = open_memory();
    assert_eq!(send(json!({"op": "close", "id": id}))["ok"], Json::Null);
    for request in [
        json!({"op": "close", "id": id}),
        json!({"op": "exec", "id": id, "sql": "SELECT 1"}),
        json!({"op": "prepare", "id": id, "sql": "SELECT 1"}),
        json!({"op": "exec", "sql": "SELECT 1"}),
    ] {
        let reply = send(request);
        assert_eq!(
            error_of(&reply),
            ("Error", "ERR_INVALID_STATE", "database is not open")
        );
    }
}

#[test]
fn reset_closes_every_connection() {
    let id = open_memory();
    reset();
    assert_eq!(
        error_of(&send(json!({"op": "exec", "id": id, "sql": "SELECT 1"}))).1,
        "ERR_INVALID_STATE"
    );
}

#[test]
fn malformed_and_unknown_requests_are_reported() {
    let garbage: Json = serde_json::from_str(&call("{", Blobs::new(), None).0).unwrap();
    assert_eq!(garbage["error"]["code"], "ERR_INVALID_STATE");
    let unknown = send(json!({"op": "vacuum"}));
    assert_eq!(
        unknown["error"]["message"],
        "unknown sqlite operation 'vacuum'"
    );
}

#[test]
fn only_the_first_statement_is_prepared() {
    let id = open_memory();
    let reply = statement("all", id, "SELECT 1 AS a; SELECT 2 AS b", json!({}));
    assert_eq!(reply["ok"]["columns"], json!(["a"]));
    assert_eq!(reply["ok"]["rows"], json!([[1]]));
    let sql = "-- note\nSELECT 3; garbage";
    for op in ["source", "expanded"] {
        let reply = statement(op, id, sql, json!({}));
        assert_eq!(reply["ok"], "-- note\nSELECT 3;");
    }
}

#[test]
fn sql_without_a_statement_gives_one_that_is_finalized() {
    let id = open_memory();
    for sql in ["", "   ", "-- just a comment"] {
        let nothing = prepared(id, sql)["ok"].clone();
        let reply = execute("run", &nothing, json!({}));
        assert_eq!(error_of(&reply).2, "statement has been finalized");
    }
}

#[test]
fn errors_without_a_sqlite_failure_are_still_sqlite_errors() {
    let reply = send(json!({"op": "open", "location": "a\u{0}b"}));
    assert_eq!(reply["error"]["code"], "ERR_SQLITE_ERROR");
    assert_eq!(reply["error"]["errcode"], 1);
    assert_eq!(reply["error"]["errstr"], "SQL logic error");
}

/// A started iterator: its statement and generation.
fn start(id: u64, sql: &str, extra: Json) -> (Json, Json) {
    let select = prepared(id, sql)["ok"].clone();
    let generation = execute("iterate", &select, extra)["ok"].clone();
    (select, generation)
}

fn pull_with((select, generation): &(Json, Json), big_ints: bool) -> Json {
    let extra = json!({"generation": generation, "bigints": big_ints});
    execute("next", select, extra)
}

fn pull(iterator: &(Json, Json)) -> Json {
    pull_with(iterator, false)
}

fn finish(iterator: &(Json, Json)) -> Json {
    execute("finish", &iterator.0, json!({}))
}

#[test]
fn an_iterator_steps_one_row_at_a_time_until_done() {
    let id = open_memory();
    let sql = "SELECT ? AS n UNION ALL SELECT 2";
    let rows = start(id, sql, json!({"positional": ["x"]}));
    assert_eq!(pull(&rows)["ok"], json!({"row": ["x"], "columns": ["n"]}));
    assert_eq!(pull(&rows)["ok"], json!({"row": [2]}));
    assert_eq!(pull(&rows)["ok"], json!({"done": true}));
}

#[test]
fn an_iterator_begins_again_with_its_statement_as_in_node_22() {
    let id = open_memory();
    let rows = start(id, "SELECT 1 AS n UNION ALL SELECT 2", json!({}));
    assert_eq!(pull(&rows)["ok"]["row"], json!([1]));
    assert_eq!(
        execute("get", &rows.0, json!({}))["ok"]["rows"],
        json!([[1]])
    );
    assert_eq!(pull(&rows)["ok"], json!({"row": [1], "columns": ["n"]}));
}

#[test]
fn an_iterator_reads_big_ints_when_asked_and_goes_on_after_an_error() {
    let id = open_memory();
    let sql = "SELECT 9007199254740993 AS n UNION ALL SELECT 2";
    let wide = pull_with(&start(id, sql, json!({})), true);
    assert_eq!(wide["ok"]["row"], json!([{"int": "9007199254740993"}]));
    let narrow = start(id, sql, json!({}));
    assert_eq!(error_of(&pull(&narrow)).1, "ERR_OUT_OF_RANGE");
    assert_eq!(pull(&narrow)["ok"]["row"], json!([2]), "as in Node");
}

#[test]
fn an_iterator_learns_the_names_again_when_the_schema_changes() {
    let id = open_memory();
    exec_ok(id, "CREATE TABLE wide(a); INSERT INTO wide VALUES (1)");
    let rows = start(id, "SELECT * FROM wide", json!({}));
    exec_ok(id, "ALTER TABLE wide ADD COLUMN b DEFAULT 5");
    assert_eq!(
        pull(&rows)["ok"],
        json!({"row": [1, 5], "columns": ["a", "b"]})
    );
}

#[test]
fn binding_errors_surface_when_the_iterator_is_created() {
    let id = open_memory();
    let reply = statement(
        "iterate",
        id,
        "SELECT ?",
        json!({"positional": [{"nope": 1}]}),
    );
    assert_eq!(error_of(&reply).1, "ERR_INVALID_ARG_TYPE");
}

#[test]
fn an_open_iterator_holds_its_table_until_finished() {
    let id = open_memory();
    exec_ok(id, "CREATE TABLE held(a); INSERT INTO held VALUES (1), (2)");
    let rows = start(id, "SELECT a FROM held", json!({}));
    assert_eq!(pull(&rows)["ok"]["row"], json!([1]));
    let drop_sql = json!({"op": "exec", "id": id, "sql": "DROP TABLE held"});
    assert_eq!(
        send(drop_sql.clone())["error"]["message"],
        "database table is locked"
    );
    assert_eq!(finish(&rows)["ok"], Json::Null);
    assert_eq!(send(drop_sql)["ok"], Json::Null);
    assert_eq!(
        finish(&rows)["ok"],
        Json::Null,
        "finishing twice is harmless"
    );
}

#[test]
fn closing_or_resetting_a_database_finalizes_its_statements() {
    let first = open_memory();
    let second = open_memory();
    let sql = "SELECT 1 AS n UNION ALL SELECT 2";
    let on_first = start(first, sql, json!({}));
    let on_second = start(second, sql, json!({}));
    let gone = ("Error", "ERR_INVALID_STATE", "statement has been finalized");
    assert_eq!(send(json!({"op": "close", "id": first}))["ok"], Json::Null);
    assert_eq!(error_of(&pull(&on_first)), gone);
    assert_eq!(pull(&on_second)["ok"]["row"], json!([1]));
    reset();
    assert_eq!(error_of(&pull(&on_second)), gone);
}

#[test]
fn a_statement_finalizes_once() {
    let id = open_memory();
    let select = prepared(id, "SELECT 1")["ok"].clone();
    assert_eq!(execute("finalize", &select, json!({}))["ok"], Json::Null);
    let again = execute("finalize", &select, json!({}));
    assert_eq!(error_of(&again).2, "statement has been finalized");
}

#[test]
fn a_name_that_is_not_utf8_is_read_lossily() {
    let directory = std::env::temp_dir().join(format!("tt-sqlite-names-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("names.db");
    let open_file = || send(json!({"op": "open", "location": file.to_str()}))["ok"].as_u64();
    let id = open_file().unwrap();
    exec_ok(id, "CREATE TABLE t(nxme TXPE); INSERT INTO t VALUES (1)");
    send(json!({"op": "close", "id": id}));
    let mut bytes = std::fs::read(&file).unwrap();
    for name in [b"nxme", b"TXPE"] {
        let at = bytes.windows(4).position(|part| part == name).unwrap();
        bytes[at + 1] = 0xff;
    }
    std::fs::write(&file, bytes).unwrap();
    let id = open_file().unwrap();
    let columns = statement("columns", id, "SELECT * FROM t", json!({}));
    assert_eq!(columns["ok"][0]["name"], "n\u{fffd}me");
    assert_eq!(columns["ok"][0]["type"], "T\u{fffd}PE");
    let row = statement("get", id, "SELECT * FROM t", json!({}));
    assert_eq!(row["ok"]["columns"], json!(["n\u{fffd}me"]));
    reset();
    std::fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn the_bundled_sqlite_has_the_functions_of_node_s() {
    let sql = "SELECT sqrt(4) + sin(0) + geopoly_area('[[0,0],[1,0],[1,1],[0,1],[0,0]]')";
    let reply = statement("get", open_memory(), sql, json!({}));
    let hint = "set LIBSQLITE3_FLAGS for the build (docs/BUILDING.md)";
    assert_eq!(reply["ok"]["rows"], json!([[3.0]]), "{hint}: {reply}");
}
