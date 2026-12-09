use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::Pin;
use std::time::Duration;

use tokio::time::timeout;
use zbus::export::futures_core::Stream;
use zbus::export::serde::Serialize;
use zbus::message::Type;
use zbus::{Connection, DynamicType, MatchRule, Message, MessageStream, OwnedVariant, Variant};

pub const TIMEOUT: Duration = Duration::from_secs(3);

pub type Props = HashMap<String, OwnedVariant>;

pub async fn call<B>(
    conn: &Connection,
    dest: &str,
    path: &str,
    interface: &str,
    method: &str,
    body: &B,
) -> Result<Message, String>
where
    B: Serialize + DynamicType,
{
    match timeout(TIMEOUT, conn.call_method(Some(dest), path, Some(interface), method, body)).await {
        Ok(reply) => reply.map_err(|e| e.to_string()),
        Err(_) => Err(format!("{dest} did not answer {method}")),
    }
}

pub fn prop<T>(props: &Props, key: &str) -> Option<T>
where
    T: TryFrom<Variant<'static>>,
    T::Error: Into<zbus::Error>,
{
    Variant::from(props.get(key)?.clone()).downcast().ok()
}

pub async fn next<S: Stream + Unpin>(stream: &mut S) -> Option<S::Item> {
    poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
}

pub async fn signals(
    conn: &Connection,
    interface: &'static str,
    member: Option<&'static str>,
) -> zbus::Result<MessageStream> {
    let mut rule = MatchRule::builder().msg_type(Type::Signal).interface(interface);
    if let Some(member) = member {
        rule = rule.member(member);
    }
    MessageStream::for_match_rule(rule.build()?, conn, None).await
}

pub async fn owner_changes(conn: &Connection) -> zbus::Result<MessageStream> {
    signals(conn, "org.freedesktop.DBus", Some("NameOwnerChanged")).await
}

pub fn vanished(msg: &Message) -> Option<String> {
    let (name, _, new_owner) = msg.body().deserialize::<(String, String, String)>().ok()?;
    new_owner.is_empty().then_some(name)
}
