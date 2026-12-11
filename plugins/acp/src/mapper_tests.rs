//! The parts of the protocol no recorded session covers: what OpenCode marks on a subagent, a retry and a compaction, the
//! requests Cursor and `elicitation/create` make, and a turn's usage where Grok puts it. The lines are written by hand from
//! each agent's docs and, for OpenCode, its source.

use super::*;

fn mapper() -> Mapper {
    let mut map = Mapper::new("Agent", "s1", "/work/demo");
    map.start();
    map.out.clear();
    map
}

fn take(map: &mut Mapper) -> Vec<Value> {
    std::mem::take(&mut map.out)
}

#[test]
fn an_iso_time_is_ms_since_1970() {
    assert_eq!(iso_ms("1970-01-01T00:00:01.250Z"), Some(1250));
    assert_eq!(iso_ms("2026-03-01T12:00:00.000Z"), Some(1_772_366_400_000));
    assert_eq!(iso_ms("soon"), None);
}

#[test]
fn a_subagents_calls_go_inside_one_item_and_its_words_stay_out() {
    let mut map = mapper();
    let child = json!({ "opencode/child-session": { "id": "ses_child", "parentID": "s1", "depth": 1, "title": "Explore the repo" } });
    map.update(&json!({ "sessionUpdate": "agent_message_chunk", "_meta": child, "content": { "type": "text", "text": "child words" } }));
    map.update(&json!({ "sessionUpdate": "tool_call", "_meta": child, "toolCallId": "ses_child:call-1", "name": "grep", "kind": "search", "status": "in_progress" }));
    let frames = take(&mut map);
    assert_eq!(frames.len(), 2, "the subagent's item, then its call; no message of the parent's");
    assert_eq!((&frames[0]["item"]["kind"], &frames[0]["item"]["name"], &frames[0]["item"]["session"]), (&json!("subagent"), &json!("Explore the repo"), &json!("ses_child")));
    assert_eq!((&frames[1]["item"]["kind"], &frames[1]["item"]["parent"]), (&json!("tool"), &json!("subagent-ses_child")));
    map.turn_started();
    map.turn_done(Ok(&json!({ "stopReason": "end_turn" })));
    let ended = take(&mut map);
    assert!(ended.iter().any(|frame| frame["item"]["id"] == "subagent-ses_child" && frame["item"]["status"] == "done"));
}

#[test]
fn a_retry_is_a_status_with_its_time_until_the_next_message_ends_it() {
    let mut map = mapper();
    map.turn_started();
    take(&mut map);
    let retry = json!({ "attempt": 2, "nextRetryAt": "1970-01-01T00:00:10.000Z", "error": { "message": "Overloaded" } });
    map.update(&json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": retry } }));
    map.update(&json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/retry": null } }));
    let frames = take(&mut map);
    assert_eq!((&frames[0]["state"], &frames[0]["detail"], &frames[0]["retry_at"]), (&json!("retrying"), &json!("Retrying, attempt 2: Overloaded"), &json!(10_000)));
    assert_eq!(frames[1]["state"], "working");
}

#[test]
fn a_compaction_is_working_while_it_runs_and_an_item_when_done_in_either_shape() {
    let mut map = mapper();
    map.update(&json!({ "sessionUpdate": "session_info_update", "_meta": { "opencode/compaction": { "status": "started", "messageId": "c1", "reason": "auto" } } }));
    map.update(&json!({ "sessionUpdate": "compaction_update", "compactionId": "c1", "status": "completed", "summary": [{ "type": "text", "text": "We built it." }] }));
    let frames = take(&mut map);
    assert_eq!((&frames[0]["state"], &frames[0]["detail"]), (&json!("working"), &json!("Compacting the conversation")));
    let item = &frames[1]["item"];
    assert_eq!((&item["kind"], &item["id"], &item["summary"]), (&json!("compaction"), &json!("compaction-c1"), &json!("We built it.")));
}

#[test]
fn an_elicitation_form_asks_its_fields_and_the_answer_goes_back_typed() {
    let mut map = mapper();
    let asked = json!({ "sessionId": "s1", "mode": "form", "message": "How should I go on?", "requestedSchema": { "type": "object", "required": ["strategy"], "properties": {
        "strategy": { "type": "string", "title": "Strategy", "oneOf": [{ "const": "safe", "title": "The safe way" }, { "const": "fast", "title": "The fast way" }] },
        "retries": { "type": "integer", "title": "Retries" },
        "tags": { "type": "array", "title": "Tags", "items": { "type": "string", "enum": ["a", "b"] } },
        "dry": { "type": "boolean", "title": "Dry run" }
    } } });
    assert_eq!(map.call("elicitation/create", &json!(7), &asked), Some(None), "the person answers it");
    let card = take(&mut map).remove(0);
    let request = &card["request"];
    assert_eq!((&request["id"], &request["kind"], &request["detail"]), (&json!("form-7"), &json!("form"), &json!("How should I go on?")));
    let questions = request["questions"].as_array().unwrap();
    assert_eq!(questions.iter().map(|question| question["id"].as_str().unwrap()).collect::<Vec<_>>(), ["dry", "retries", "strategy", "tags"]);
    let strategy = questions.iter().find(|question| question["id"] == "strategy").unwrap();
    assert_eq!((&strategy["required"], &strategy["options"][1]["value"], &strategy["options"][1]["label"]), (&json!(true), &json!("fast"), &json!("The fast way")));
    let answer = map.answer("form-7", "accept", None, Some(&json!({ "strategy": "fast", "retries": "3", "tags": ["a"], "dry": "true" }))).unwrap();
    assert_eq!(answer["id"], 7);
    assert_eq!(answer["result"], json!({ "action": "accept", "content": { "strategy": "fast", "retries": 3, "tags": ["a"], "dry": true } }));
    // A mode that wasn't advertised is cancelled, not left unanswered.
    assert_eq!(map.call("elicitation/create", &json!(8), &json!({ "mode": "url", "url": "https://example.com" })), Some(Some(json!({ "action": "cancel" }))));
}

#[test]
fn cursors_questions_and_plans_are_cards_answered_in_its_shapes() {
    let mut map = mapper();
    map.call("cursor/ask_question", &json!(3), &json!({ "toolCallId": "t1", "questions": [{ "id": "q1", "prompt": "Which mode?", "options": [{ "id": "agent", "label": "Agent" }, { "id": "plan", "label": "Plan" }], "allowMultiple": false }] }));
    let card = take(&mut map).remove(0);
    assert_eq!((&card["request"]["kind"], &card["request"]["title"], &card["request"]["questions"][0]["options"][1]["value"]), (&json!("question"), &json!("Agent has a question"), &json!("plan")));
    let answer = map.answer("ask-3", "submit", None, Some(&json!({ "q1": "plan" }))).unwrap();
    assert_eq!(answer["result"], json!({ "outcome": { "outcome": "answered", "answers": [{ "questionId": "q1", "selectedOptionIds": ["plan"] }] } }));
    take(&mut map);

    map.call("cursor/create_plan", &json!(4), &json!({ "toolCallId": "t2", "name": "Tabs", "plan": "1. Look.\n2. Fix.", "todos": [{ "id": "a", "content": "Look", "status": "completed" }, { "id": "b", "content": "Fix", "status": "pending" }] }));
    let frames = take(&mut map);
    assert_eq!(frames[0]["type"], "tasks");
    assert_eq!((&frames[1]["request"]["kind"], &frames[1]["request"]["detail"]), (&json!("plan"), &json!("1. Look.\n2. Fix.")));
    let rejected = map.answer("plan-4", "keep", Some("smaller steps"), None).unwrap();
    assert_eq!(rejected["result"], json!({ "outcome": { "outcome": "rejected", "reason": "smaller steps" } }));

    // Stop cancels what is open, in the shape each is answered in.
    map.call("cursor/ask_question", &json!(5), &json!({ "toolCallId": "t3", "questions": [] }));
    assert_eq!(map.cancel()[0]["result"], json!({ "outcome": { "outcome": "cancelled" } }));
}

#[test]
fn cursors_todo_updates_merge_by_id_and_a_task_is_a_subagent() {
    let mut map = mapper();
    let todos = |list: Value, merge: bool| json!({ "toolCallId": "t", "todos": list, "merge": merge });
    map.call("cursor/update_todos", &json!(1), &todos(json!([{ "id": "1", "content": "One", "status": "pending" }, { "id": "2", "content": "Two", "status": "pending" }]), false));
    map.call("cursor/update_todos", &Value::Null, &todos(json!([{ "id": "2", "content": "Two", "status": "in_progress" }, { "id": "3", "content": "Three", "status": "pending" }]), true));
    let frames = take(&mut map);
    let last = frames.last().unwrap();
    let list: Vec<(&str, &str)> = last["items"].as_array().unwrap().iter().map(|task| (task["text"].as_str().unwrap(), task["status"].as_str().unwrap())).collect();
    assert_eq!(list, [("One", "pending"), ("Two", "running"), ("Three", "pending")]);
    assert_eq!(map.call("cursor/task", &json!(2), &json!({ "toolCallId": "t9", "description": "Explore codebase", "prompt": "Find auth", "subagentType": "explore" })).map(|answer| answer.is_some()), Some(true));
    assert_eq!(take(&mut map)[0]["item"]["name"], "Explore codebase");
    assert_eq!(map.call("cursor/unheard_of", &json!(3), &json!({})), None);
}

#[test]
fn a_turns_usage_is_read_where_the_agent_puts_it() {
    let mut map = mapper();
    map.turn_started();
    take(&mut map);
    map.turn_done(Ok(&json!({ "stopReason": "end_turn", "_meta": { "usage": { "inputTokens": 5, "outputTokens": 7 } } })));
    assert_eq!(take(&mut map)[0]["spend"], json!({ "input": 5, "output": 7, "cache_read": 0, "cache_write": 0 }));
}
