use super::*;
use codex_extension_api::ExtensionData;
use codex_protocol::models::ResponseItem;
use std::sync::Arc;

#[test]
fn async_mail_preserves_payload_origin_and_is_taken_once() {
    let mailboxes = Mailboxes::default();
    let agent = ThreadId::new();
    let updates = mailboxes.watch(agent);
    let origin = Arc::new(ExtensionData::new("origin-turn"));
    let input = vec![TurnInput::ResponseItem(ResponseItem::Other.into())];
    mailboxes
        .enqueue_deliveries(
            agent,
            None,
            vec![AgentMailboxDelivery::async_result(
                input.clone(),
                Arc::clone(&origin),
            )],
        )
        .expect("enqueue async result");
    assert!(*updates.borrow());
    let mut deliveries = mailboxes.take_deliveries(agent);
    assert_eq!(deliveries.len(), 1);
    let AgentMailboxDelivery(AgentMailboxPayload::AsyncResult {
        input: delivered,
        origin: delivered_origin,
    }) = deliveries.pop().unwrap()
    else {
        panic!("expected async result");
    };
    assert_eq!(delivered, input);
    assert!(Arc::ptr_eq(&delivered_origin, &origin));
    assert!(!*updates.borrow());
    assert!(mailboxes.take_deliveries(agent).is_empty());
}
