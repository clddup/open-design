use super::*;

#[tokio::test]
async fn independent_reads_arrive_in_order_on_all_transports() -> Result<()> {
    let chat = json!({"choices":[{"delta":{"tool_calls":[
        {"index":0,"id":"a","function":{"name":"get_canvas","arguments":"{}"}},
        {"index":1,"id":"b","function":{"name":"search_nodes","arguments":"{\"query\":\"Title\"}"}}
    ]},"finish_reason":"tool_calls"}]});
    let response = json!({"type":"response.completed","response":{"status":"completed","output":[
        {"type":"function_call","call_id":"a","name":"get_canvas","arguments":"{}","status":"completed"},
        {"type":"function_call","call_id":"b","name":"search_nodes","arguments":"{\"query\":\"Title\"}","status":"completed"}
    ]}});
    let mut messages = Vec::new();
    for (index, name, args) in [
        (0, "get_canvas", json!({})),
        (1, "search_nodes", json!({"query":"Title"})),
    ] {
        messages.extend([
            json!({"type":"content_block_start","index":index,"content_block":{"type":"tool_use","name":name,"id":format!("tool-{index}")}}),
            json!({"type":"content_block_delta","index":index,"delta":{"type":"input_json_delta","partial_json":args.to_string()}}),
            json!({"type":"content_block_stop","index":index}),
        ]);
    }
    messages.extend([
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        json!({"type":"message_stop"}),
    ]);
    for (provider, events) in [
        (Provider::OpenAi, vec![chat]),
        (Provider::Responses, vec![response]),
        (Provider::Anthropic, messages),
    ] {
        let (result, _) = connected(provider).await?.finish(events).await?;
        let calls = result?.calls;
        assert_eq!(calls.len(), 2, "{provider:?}");
        assert_eq!(calls[0].name, "get_canvas");
        assert_eq!(calls[1].name, "search_nodes");
        assert_eq!(calls[1].arguments["query"], "Title");
    }
    Ok(())
}
