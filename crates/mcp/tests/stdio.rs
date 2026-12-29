// SPDX-License-Identifier: AGPL-3.0-only
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};
use term_organize_mcp::catalogs::catalogs;

const TIMEOUT: Duration = Duration::from_secs(60);

struct Client {
    child: Child,
    lines: mpsc::Receiver<String>,
    stderr: Option<thread::JoinHandle<String>>,
    dir: PathBuf,
}

impl Client {
    fn start(args: &[&str]) -> Self {
        // Exercise paths like those of domain-joined Linux accounts.
        let dir = std::env::temp_dir().join(format!(
            "termorganize-mcp-{}@corp.example.com",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir(&dir).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_term-organize-mcp"))
            .env_remove("TERM_ORGANIZE_MCP_READONLY")
            .env_remove("TERMORGANIZE_DATA")
            .args(args)
            .arg("--data-dir")
            .arg(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn term-organize-mcp");
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut stderr = child.stderr.take().unwrap();
        let stderr = thread::spawn(move || {
            let mut text = String::new();
            stderr.read_to_string(&mut text).unwrap();
            text
        });
        let (tx, lines) = mpsc::channel();
        thread::spawn(move || loop {
            let mut line = String::new();
            if stdout.read_line(&mut line).unwrap() == 0 || tx.send(line).is_err() {
                break;
            }
        });
        Self {
            child,
            lines,
            stderr: Some(stderr),
            dir,
        }
    }

    fn initialize(&mut self) {
        self.send(json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "term-organize-test", "version": "0.0.0" }
            }
        }));
        let result = self.result(1);
        assert_eq!(result["protocolVersion"], "2025-06-18");
        assert!(result["instructions"]
            .as_str()
            .unwrap()
            .contains("Not affiliated"));
        self.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
    }

    fn write(&mut self, bytes: &[u8]) {
        let stdin = self.child.stdin.as_mut().unwrap();
        stdin.write_all(bytes).unwrap();
        stdin.flush().unwrap();
    }

    fn send(&mut self, message: Value) {
        self.write(format!("{message}\n").as_bytes());
    }

    // Consume exactly one line. Skipping output until an ID matches can hide
    // stray notifications, duplicate replies and non-JSON diagnostics.
    fn receive(&self) -> Value {
        let line = self.lines.recv_timeout(TIMEOUT).expect("missing response");
        assert!(line.ends_with('\n'));
        let response: Value = serde_json::from_str(&line).expect("JSON-RPC stdout");
        assert_eq!(response["jsonrpc"], "2.0");
        assert!(response.get("id").is_some());
        assert_ne!(
            response.get("result").is_some(),
            response.get("error").is_some()
        );
        response
    }

    fn result(&self, id: impl Into<Value>) -> Value {
        let mut response = self.receive();
        assert_eq!(response["id"], id.into());
        assert!(response.get("error").is_none(), "{}", response["error"]);
        response["result"].take()
    }

    fn list_tools(&mut self) -> Vec<String> {
        self.send(json!({"jsonrpc": "2.0", "id": "list", "method": "tools/list"}));
        self.result("list")["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    }

    fn call(&mut self, id: i32, name: &str, arguments: Value) -> Value {
        self.send(tool_request(id, name, arguments));
        structured(self.result(id))
    }

    fn finish(mut self) {
        drop(self.child.stdin.take());
        let start = Instant::now();
        while self.child.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < TIMEOUT, "server did not exit at EOF");
            thread::sleep(Duration::from_millis(10));
        }
        let diagnostics = self.stderr.take().unwrap().join().unwrap();
        assert!(self.child.wait().unwrap().success(), "{diagnostics}");
        assert!(diagnostics.is_empty(), "{diagnostics}");
        assert!(
            matches!(
                self.lines.recv_timeout(TIMEOUT),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "unexpected extra output"
        );
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn tool_request(id: impl Into<Value>, name: &str, arguments: Value) -> Value {
    json!({
        "jsonrpc": "2.0", "id": id.into(), "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    })
}

fn structured(mut result: Value) -> Value {
    let body = result["structuredContent"].take();
    let blocks = result["content"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0]["type"], "text");
    let text: Value = serde_json::from_str(blocks[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(text, body);
    assert_eq!(result["isError"], body.get("error").is_some());
    if let Some(error) = body.get("error") {
        assert!(!error["message"].as_str().unwrap().trim().is_empty());
    }
    body
}

#[test]
fn stdio_initialize_lists_tools_and_creates_a_plan() {
    let mut client = Client::start(&[]);
    client.initialize();
    let names = client.list_tools();
    for name in ["list_terms", "create_plan", "delete_plan"] {
        assert!(names.iter().any(|s| s == name));
    }
    let body = client.call(2, "list_terms", json!({}));
    let codes: Vec<&str> = body["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|term| term["term"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["202730", "202710"]);

    let plan = client.call(
        3,
        "create_plan",
        json!({ "name": "From stdio", "terms": ["Fall 2026"] }),
    );
    assert_eq!(plan["name"], "From stdio");
    assert_eq!(plan["revision"], 1);
    assert!(plan["id"].as_str().unwrap().len() > 8);
    client.finish();
}

#[test]
fn read_only_call_returns_read_only_and_hides_writes() {
    let mut client = Client::start(&["--read-only"]);
    client.initialize();
    let names = client.list_tools();
    assert!(names.iter().any(|s| s == "list_plans"));
    for (i, name) in [
        "create_plan",
        "rename_plan",
        "add_course",
        "remove_course",
        "move_course",
        "set_section",
        "set_credits",
        "apply_reorganize",
        "delete_plan",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(!names.iter().any(|s| s == name));
        let body = client.call(i as i32 + 2, name, json!({ "name": "Nope" }));
        assert_eq!(body["error"]["code"], "read_only");
    }
    assert!(!client.dir.join("user.json").exists());
    client.finish();
}

#[test]
fn storage_errors_keep_the_path_and_reason_without_echoing_file_contents() {
    let mut client = Client::start(&[]);
    client.initialize();
    let path = client.dir.join("user.json");
    let broken = r#"{"name":"PRIVATE_MARKER@example.org","#;
    std::fs::write(&path, broken).unwrap();
    for result in [
        client.call(2, "list_plans", json!({})),
        client.call(3, "create_plan", json!({"name":"New plan"})),
    ] {
        assert_eq!(result["error"]["code"], "storage_error");
        let message = result["error"]["message"].as_str().unwrap();
        assert!(message.starts_with(&format!("{} is malformed JSON", path.display())));
        assert!(!message.contains("PRIVATE_MARKER"));
    }
    assert_eq!(std::fs::read_to_string(path).unwrap(), broken);
    client.finish();
}

#[test]
fn argument_errors_name_the_schema_field_without_echoing_client_data() {
    let mut client = Client::start(&[]);
    client.initialize();
    let cases = [
        ("get_plan", json!({}), "Missing required argument 'plan_id'"),
        (
            "get_plan",
            json!({"PRIVATE_MARKER": "anything"}),
            "Missing required argument 'plan_id'",
        ),
        (
            "create_plan",
            json!({ "name": "Bad terms", "terms": [{ "term": "PRIVATE_MARKER" }] }),
            "Invalid argument 'terms'",
        ),
        (
            "rename_plan",
            json!({ "plan_id": "11111111-1111-1111-1111-111111111111", "name": "Untitled" }),
            "Missing required argument 'expected_revision'",
        ),
        (
            "rename_plan",
            json!({ "plan_id": "11111111-1111-1111-1111-111111111111", "name": "Untitled", "expected_revision": "PRIVATE_MARKER" }),
            "Invalid argument 'expected_revision'",
        ),
        (
            "search_courses",
            json!({"term":"202710","level":"PRIVATE_MARKER"}),
            "Invalid argument 'level'",
        ),
        (
            "suggest_schedule",
            json!({"term":"202710","courses":[{"subject":"CS","number":{"PRIVATE_MARKER":1}}]}),
            "Invalid argument 'courses'",
        ),
    ];
    for (index, (name, arguments, expected)) in cases.into_iter().enumerate() {
        let body = client.call(index as i32 + 2, name, arguments);
        assert_eq!(body["error"]["code"], "invalid_argument");
        let message = body["error"]["message"].as_str().unwrap();
        assert!(message.starts_with(expected), "{message}");
        assert!(!body.to_string().contains("PRIVATE_MARKER"));
    }
    assert_eq!(
        client.call(9, "missing", json!({}))["error"]["code"],
        "unknown_tool"
    );
    assert!(!client.dir.join("user.json").exists());
    client.finish();
}

#[test]
fn pipelined_catalog_responses_are_complete_lines_and_keep_distinct_ids() {
    let mut client = Client::start(&[]);
    client.initialize();
    let index = &catalogs()[0];
    let (course, sections) = index
        .sections_by_course
        .iter()
        .max_by_key(|(_, sections)| sections.len())
        .unwrap();
    let term = &index.catalog.term.code;
    let search = tool_request(
        0,
        "search_courses",
        json!({"term": term, "limit": u32::MAX}),
    );
    let get = tool_request(
        "0",
        "get_course",
        json!({
            "term": term, "subject": course.subject, "number": course.number
        }),
    );
    client.write(format!("\r\n{search}\r\n{get}\n").as_bytes());
    // Leave the next line unfinished while the server sends both large replies.
    client.write(br#"{"jsonrpc":"2.0","id":-7,"method":"pi"#);
    let mut seen = [false; 2];
    for _ in 0..2 {
        let mut response = client.receive();
        let body = structured(response["result"].take());
        if response["id"] == 0 {
            assert_eq!(body["courses"].as_array().unwrap().len(), 100);
            seen[0] = true;
        } else {
            assert_eq!(response["id"], "0");
            let rows = body["sections"].as_array().unwrap();
            assert_eq!(rows.len(), sections.len());
            for (row, section) in rows.iter().zip(sections) {
                assert_eq!(row["crn"], section.crn);
                assert_eq!(row["seats_remaining"], section.open_seats());
                assert_eq!(row["seat_capacity"], section.seat_capacity);
                assert_eq!(row["waitlist_count"], section.waitlist_count);
                assert_eq!(row["waitlist_capacity"], section.waitlist_capacity);
            }
            seen[1] = true;
        }
    }
    assert_eq!(seen, [true, true]);
    client.write(b"ng\"}\r\n");
    assert_eq!(client.result(-7), json!({}));
    client.finish();
}

fn expect_error(client: &Client, id: Value, code: i32) {
    let response = client.receive();
    assert_eq!(response["id"], id);
    assert_eq!(response["error"]["code"], code);
    assert!(!response["error"]["message"].as_str().unwrap().is_empty());
    assert!(!response.to_string().contains("PRIVATE_MARKER"));
}

#[test]
fn malformed_lines_are_recoverable_before_and_after_initialization() {
    let mut client = Client::start(&[]);
    client.write(b"\n \t\r\n{\"PRIVATE_MARKER\":\n");
    expect_error(&client, Value::Null, -32700);
    client.send(json!({"jsonrpc":"2.0", "method":"notifications/initialized"}));
    client.send(json!({"jsonrpc":"2.0", "id":"bad-init", "method":"initialize", "params":{}}));
    expect_error(&client, json!("bad-init"), -32602);
    client.send(tool_request(0, "create_plan", json!({"name":"Too early"})));
    expect_error(&client, json!(0), -32600);
    client.initialize();

    client.write(b"\xff\n");
    expect_error(&client, Value::Null, -32700);
    for value in [
        json!(null),
        json!(true),
        json!([]),
        json!([tool_request(8, "create_plan", json!({"name":"Batch"}))]),
        json!({"jsonrpc":"2.0","method":"ping","id":null}),
        json!({"jsonrpc":"2.0","method":"ping","id":1.5}),
        json!({"jsonrpc":"2.0","method":"ping","id":{"PRIVATE_MARKER":1}}),
    ] {
        client.send(value);
        expect_error(&client, Value::Null, -32600);
    }
    for value in [
        json!({"jsonrpc":"1.0","method":"ping","id":"x"}),
        json!({"jsonrpc":"2.0","method":5,"id":"x"}),
        json!({"jsonrpc":"2.0","id":"x"}),
        json!({"jsonrpc":"2.0","id":"x","method":"ping","result":{}}),
        json!({"jsonrpc":"2.0","id":"x","method":"initialize","params":{}}),
    ] {
        client.send(value);
        expect_error(&client, json!("x"), -32600);
    }
    client.send(json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Parse error"}}));
    client.send(json!({"jsonrpc":"2.0","method":"unknown/notification"}));
    client.send(json!({"jsonrpc":"2.0","method":"tools/call",
        "params":{"name":"create_plan","arguments":{"name":"No request ID"}}}));
    client.send(json!({"jsonrpc":"2.0","method":"PRIVATE_MARKER","id":-5}));
    expect_error(&client, json!(-5), -32601);
    for (index, params) in [
        json!({}),
        json!(null),
        json!([]),
        json!({"name":5}),
        json!({"name":"create_plan","arguments":["PRIVATE_MARKER"]}),
        json!({"name":"list_terms","arguments":null}),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("call-{index}");
        client.send(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":params}));
        expect_error(&client, json!(id), -32602);
    }
    client.send(json!({"jsonrpc":"2.0","id":99,"method":"tools/list","params":{"cursor":false}}));
    expect_error(&client, json!(99), -32602);
    assert_eq!(
        client.call(100, "list_plans", json!({})),
        json!({"plans":[]})
    );
    assert!(!client.dir.join("user.json").exists());
    client.finish();
}

#[test]
fn oversized_input_discards_the_whole_line_and_recovers() {
    let mut client = Client::start(&[]);
    client.initialize();
    let padding = vec![b' '; rmcp::transport::async_rw::DEFAULT_MAX_LINE_LENGTH];
    client.write(&padding);
    client.send(tool_request(2, "create_plan", json!({"name":"Discarded"})));
    expect_error(&client, Value::Null, -32600);
    client.send(json!({"jsonrpc":"2.0","method":"ping","id":"next"}));
    assert_eq!(client.result("next"), json!({}));
    assert!(!client.dir.join("user.json").exists());
    client.finish();
}

#[test]
fn eof_does_not_dispatch_an_unterminated_write() {
    Client::start(&[]).finish();
    let mut client = Client::start(&[]);
    client.send(json!({"jsonrpc":"2.0","id":"early","method":"ping"}));
    assert_eq!(client.result("early"), json!({}));
    client.initialize();
    let write = tool_request(2, "create_plan", json!({"name":"Incomplete"}));
    client.write(write.to_string().as_bytes());
    drop(client.child.stdin.take());
    assert!(matches!(
        client.lines.recv_timeout(TIMEOUT),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert!(!client.dir.join("user.json").exists());
    client.finish();
}

#[test]
fn invalid_terms_and_times_do_not_alias_real_offerings_or_modify_a_plan() {
    let mut client = Client::start(&[]);
    client.initialize();
    for (term, code) in [
        ("Fall 2147483647", "invalid_argument"),
        ("Spring -2147483648", "invalid_argument"),
        ("Fall +2026", "invalid_argument"),
        ("202714", "not_found"),
        ("202732", "not_found"),
    ] {
        for (name, args) in [
            (
                "create_plan",
                json!({"name":"Invalid", "terms":["Fall 2026",term]}),
            ),
            ("reorganize_plan", json!({"plan":{"terms":[{"term":term}]}})),
            ("search_courses", json!({"term":term})),
        ] {
            let response = client.call(2, name, args);
            assert_eq!(response["error"]["code"], code, "{name} {term}");
        }
    }
    for time in [
        "1.2pm", "1.7:00", "0008am", "8:00", "24:00", "00am", "12:60pm",
    ] {
        let response = client.call(
            3,
            "suggest_schedule",
            json!({
                "term":"202710", "courses":[{"subject":"CS","number":"2100"}],
                "constraints":{"no_classes_before":time}
            }),
        );
        assert_eq!(response["error"]["code"], "invalid_argument", "{time}");
    }
    assert!(!client.dir.join("user.json").exists());
    let plan = client.call(
        4,
        "create_plan",
        json!({"name":"Valid","terms":["Fall 2028","202730"]}),
    );
    assert_eq!(plan["terms"][0]["term"], "202730");
    assert_eq!(plan["terms"][1]["term"], "Fall 2028");
    client.finish();
}

#[test]
fn duplicate_crns_report_each_real_overlap_once() {
    let mut client = Client::start(&[]);
    client.initialize();
    let index = catalogs()
        .iter()
        .find(|index| index.catalog.term.code == "202710")
        .unwrap();
    let first = index
        .catalog
        .sections
        .iter()
        .find(|section| {
            section.subject == "CS" && section.number == "2100" && section.conflicts_with(section)
        })
        .unwrap();
    let second = index
        .catalog
        .sections
        .iter()
        .find(|section| section.crn != first.crn && section.conflicts_with(first))
        .unwrap();
    let checked = client.call(
        2,
        "check_schedule",
        json!({
            "term":"202710",
            "crns":[first.crn, format!(" {} ",first.crn), "00000", second.crn, second.crn, "00000"]
        }),
    );
    assert_eq!(checked["unknown_crns"], json!(["00000"]));
    assert_eq!(checked["clashes"].as_array().unwrap().len(), 1);
    assert_eq!(checked["clashes"][0]["first"], first.crn);
    assert_eq!(checked["clashes"][0]["second"], second.crn);

    let mut plan = client.call(
        3,
        "create_plan",
        json!({"name":"Repeat", "terms":["202710"]}),
    );
    for id in [4, 5] {
        plan = client.call(
            id,
            "add_course",
            json!({
                "plan_id":plan["id"], "expected_revision":plan["revision"], "term":"202710",
                "subject":first.subject, "number":first.number, "crn":first.crn
            }),
        );
    }
    assert_eq!(
        plan["validation"]["duplicates"].as_array().unwrap().len(),
        1
    );
    assert_eq!(plan["validation"]["clashes"], json!([]));
    client.finish();
}

#[test]
fn schema_and_lookup_errors_do_not_echo_private_values() {
    let mut client = Client::start(&[]);
    client.initialize();
    for (id, (name, args, code)) in [
        (
            "rename_plan",
            json!({"plan_id":"bad","name":"N","expected_revision":"PRIVATE_MARKER"}),
            "invalid_argument",
        ),
        (
            "search_courses",
            json!({"term":"202710", "level":"PRIVATE_MARKER"}),
            "invalid_argument",
        ),
        ("PRIVATE_MARKER", json!({}), "unknown_tool"),
        (
            "get_course",
            json!({"term":"202710","subject":"CS","number":"PRIVATE_MARKER@example.org"}),
            "not_found",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let result = client.call(2 + id as i32, name, args);
        assert_eq!(result["error"]["code"], code);
        assert!(!result.to_string().contains("PRIVATE_MARKER"));
    }
    assert!(!client.dir.join("user.json").exists());
    client.finish();
}

#[test]
fn quoted_addresses_are_filtered_before_copying_plan_text_to_both_formats() {
    let mut client = Client::start(&[]);
    client.initialize();
    let name = r#"Draft "test alias"@outside.test and "other"@neu.edu keep@NEU.edu"#;
    let created = client.call(2, "create_plan", json!({"name":name}));
    let listed = client.call(3, "list_plans", json!({}));
    assert_eq!(created["name"], "Draft and keep@NEU.edu");
    assert_eq!(listed["plans"][0]["name"], created["name"]);
    let saved = termorganize_core::store::load_user_checked(&client.dir).unwrap();
    assert_eq!(saved.degree_plans[0].name, name);
    client.finish();
}

#[test]
fn imported_fields_stay_private_in_tool_results_and_intact_on_disk() {
    use termorganize_core::model::{DegreePlan, DegreePlanCourse, DegreePlanTerm, PlanSeason};
    use termorganize_core::{store, UserData};

    let mut client = Client::start(&[]);
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    term.courses.push(DegreePlanCourse::other(
        "Transfer (ID_MARKER)",
        "Elective NAME_MARKER contact@outside.test",
        3.0,
    ));
    let mut data = UserData::default();
    let id = data.add_degree_plan(DegreePlan {
        name: "Draft NAME_MARKER - ID_MARKER".into(),
        student_name: Some("NAME_MARKER".into()),
        student_id: Some("ID_MARKER".into()),
        imported_from: Some("SOURCE_MARKER.pdf".into()),
        program: Some("PROGRAM_MARKER".into()),
        terms: vec![term],
        ..Default::default()
    });
    store::save_user(&client.dir, &data).unwrap();
    client.initialize();
    let listed = client.call(2, "list_plans", json!({}));
    let read = client.call(3, "get_plan", json!({"plan_id":id}));
    assert_eq!(listed["plans"][0]["name"], "Draft [redacted] - [redacted]");
    assert_eq!(
        read["terms"][0]["courses"][0]["label"],
        "Transfer ([redacted])"
    );
    let preview = client.call(4, "reorganize_plan", json!({"plan_id":id}));
    let applied = client.call(
        5,
        "apply_reorganize",
        json!({"plan_id":id,"expected_revision":1}),
    );
    let renamed = client.call(
        6,
        "rename_plan",
        json!({
            "plan_id":id,"name":"New contact@outside.test allowed@NEU.edu","expected_revision":1
        }),
    );
    assert_eq!(renamed["name"], "New allowed@NEU.edu");
    assert_eq!(renamed["revision"], 2);
    let stale = client.call(
        7,
        "delete_plan",
        json!({"plan_id":id,"confirm":true,"expected_revision":1}),
    );
    assert_eq!(stale["error"]["code"], "revision_conflict");
    for body in [listed, read, preview, applied, renamed, stale] {
        let text = body.to_string();
        for private in [
            "studentName",
            "studentId",
            "studentID",
            "student_name",
            "student_id",
            "_MARKER",
            "outside.test",
        ] {
            assert!(!text.contains(private), "leaked {private}");
        }
    }
    let saved = &store::load_user_checked(&client.dir).unwrap().degree_plans[0];
    assert_eq!(saved.student_name.as_deref(), Some("NAME_MARKER"));
    assert_eq!(saved.student_id.as_deref(), Some("ID_MARKER"));
    assert_eq!(saved.terms[0].courses[0].label, "Transfer (ID_MARKER)");
    assert_eq!(saved.name, "New contact@outside.test allowed@NEU.edu");
    client.finish();
}

#[test]
fn imported_fields_are_private_on_other_plans_and_new_writes() {
    use termorganize_core::model::{
        CourseKey, DegreePlan, DegreePlanCourse, DegreePlanTerm, PlanSeason,
    };
    use termorganize_core::{store, UserData};

    let mut client = Client::start(&[]);
    let mut data = UserData::default();
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    term.courses.push(DegreePlanCourse::other(
        "Transfer (ID_MARKER)",
        "Notes for TEST NAME",
        3.0,
    ));
    term.courses.push(DegreePlanCourse::catalog(
        CourseKey::parse("CS 2100").unwrap(),
        "TEST NAME / ID_MARKER",
        4.0,
    ));
    let manual = data.add_degree_plan(DegreePlan {
        name: "TEST NAME backup - ID_MARKER".into(),
        terms: vec![term],
        ..Default::default()
    });
    data.add_degree_plan(DegreePlan {
        student_name: Some(" TEST NAME ".into()),
        student_id: Some("ID_MARKER".into()),
        ..Default::default()
    });
    store::save_user(&client.dir, &data).unwrap();
    client.initialize();

    let listed = client.call(2, "list_plans", json!({}));
    let read = client.call(3, "get_plan", json!({"plan_id":manual}));
    assert_eq!(listed["plans"][0]["name"], "[redacted] backup - [redacted]");
    assert_eq!(read["name"], listed["plans"][0]["name"]);
    let rows = &read["terms"][0]["courses"];
    assert_eq!(rows[0]["label"], "Transfer ([redacted])");
    assert_eq!(rows[0]["title"], "Notes for [redacted]");
    assert_eq!(rows[1]["title"], "[redacted] / [redacted]");
    assert_eq!(rows[1]["number"], "2100");

    let name = "TEST NAME / ID_MARKER / ID_MARKER2 / test name";
    let created = client.call(4, "create_plan", json!({"name":name}));
    assert_eq!(
        created["name"],
        "[redacted] / [redacted] / ID_MARKER2 / test name"
    );
    let saved = store::load_user_checked(&client.dir).unwrap();
    assert_eq!(saved.degree_plans[0].name, data.degree_plans[0].name);
    assert_eq!(saved.degree_plans[0].terms, data.degree_plans[0].terms);
    assert_eq!(saved.degree_plans[2].name, name);
    client.finish();
}

#[test]
fn imported_names_stay_hidden_after_address_cleanup_and_overlapping_matches() {
    use termorganize_core::model::{DegreePlan, DegreePlanCourse, DegreePlanTerm, PlanSeason};
    use termorganize_core::{store, UserData};

    let mut client = Client::start(&[]);
    let mut term = DegreePlanTerm::new(PlanSeason::Fall, 2026);
    term.courses.push(DegreePlanCourse::other(
        "Jane contact@outside.test Doe",
        "Jane  Doe contact@outside.test",
        3.0,
    ));
    let mut data = UserData::default();
    let joined = data.add_degree_plan(DegreePlan {
        name: "Jane contact@outside.test Doe".into(),
        terms: vec![term],
        ..Default::default()
    });
    let overlapped = data.add_degree_plan(DegreePlan {
        name: "ALI LI LI".into(),
        ..Default::default()
    });
    for name in ["Jane Doe", "LI LI"] {
        data.add_degree_plan(DegreePlan {
            student_name: Some(name.into()),
            ..Default::default()
        });
    }
    store::save_user(&client.dir, &data).unwrap();
    client.initialize();

    // Client::call checks that the text block matches structuredContent.
    let listed = client.call(2, "list_plans", json!({}));
    assert_eq!(listed["plans"][0]["name"], "[redacted]");
    assert_eq!(listed["plans"][1]["name"], "ALI [redacted]");
    let read = client.call(3, "get_plan", json!({"plan_id":joined}));
    assert_eq!(read["name"], "[redacted]");
    let row = &read["terms"][0]["courses"][0];
    assert_eq!(row["label"], "[redacted]");
    assert_eq!(row["title"], "[redacted] ");
    let other = client.call(4, "get_plan", json!({"plan_id":overlapped}));
    assert_eq!(other["name"], "ALI [redacted]");

    let saved = store::load_user_checked(&client.dir).unwrap();
    for (after, before) in saved.degree_plans.iter().zip(&data.degree_plans) {
        assert_eq!(after.name, before.name);
        assert_eq!(after.terms, before.terms);
    }
    client.finish();
}

#[test]
fn pinned_section_has_the_same_availability_and_instructors_across_tools() {
    let mut client = Client::start(&[]);
    client.initialize();
    let fall = catalogs()
        .iter()
        .find(|c| c.catalog.term.code == "202710")
        .unwrap();
    let source = fall
        .catalog
        .sections
        .iter()
        .find(|section| {
            fall.course(&section.course_key()).is_some()
                && section
                    .instructors
                    .iter()
                    .flatten()
                    .any(|i| i.email.is_some())
        })
        .unwrap();
    let course = client.call(
        2,
        "get_course",
        json!({
            "term":"202710", "subject":source.subject, "number":source.number
        }),
    );
    let section = course["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["crn"] == source.crn)
        .unwrap();
    assert!(section["instructors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["email"].is_string()));
    let key = json!({"subject":source.subject, "number":source.number, "crn":source.crn});
    let schedules = client.call(
        3,
        "suggest_schedule",
        json!({
            "term":"Fall 2026", "courses":[key]
        }),
    );
    let mut suggested = section.clone();
    suggested["subject"] = json!(source.subject);
    suggested["number"] = json!(source.number);
    assert_eq!(schedules["schedules"][0]["sections"], json!([suggested]));

    let plan = client.call(4, "create_plan", json!({"name":"Pin","terms":["202710"]}));
    let mut add = key;
    add["plan_id"] = plan["id"].clone();
    add["term"] = json!("202710");
    add["expected_revision"] = plan["revision"].clone();
    let added = client.call(5, "add_course", add);
    let loaded = client.call(6, "get_plan", json!({"plan_id":plan["id"]}));
    for response in [added, loaded] {
        assert_eq!(&response["terms"][0]["courses"][0]["section"], section);
    }
    client.finish();
}
