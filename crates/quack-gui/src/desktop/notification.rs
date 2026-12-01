pub(crate) async fn notify(title: &str, body: &str) {
    #[cfg(all(unix, not(target_os = "macos")))]
    let result = show_notification(title, body).await;
    #[cfg(any(windows, target_os = "macos"))]
    let result = {
        let (title, body) = (title.to_owned(), body.to_owned());
        tokio::task::spawn_blocking(move || show_notification(&title, &body))
            .await
            .map_err(|err| err.to_string())
            .and_then(|result| result.map_err(|err| err.to_string()))
    };
    if let Err(err) = result {
        tracing::debug!(%err, "desktop notification unavailable");
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn show_notification(title: &str, body: &str) -> zbus::Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;

    let bus = zbus::Connection::session().await?;
    let actions: &[&str] = &[];
    let hints = HashMap::<&str, Value<'_>>::new();
    let reply = bus
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &("quack", 0u32, "", title, body, actions, hints, -1i32),
        )
        .await?;
    reply.body().deserialize::<u32>()?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn show_notification(title: &str, body: &str) -> Result<(), mac_notification_sys::error::Error> {
    mac_notification_sys::Notification::new()
        .title(title)
        .message(body)
        .asynchronous(true)
        .send()
        .map(|_| ())
}

#[cfg(windows)]
fn show_notification(title: &str, body: &str) -> windows::core::Result<()> {
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::h;

    // Keep the registered Windows PowerShell identity used for unpackaged builds.
    let app_id =
        h!(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe");
    let toast = ToastNotification::CreateToastNotification(&toast_content(title, body)?)?;
    ToastNotificationManager::CreateToastNotifierWithId(app_id)?.Show(&toast)
}

#[cfg(windows)]
fn toast_content(
    title: &str,
    body: &str,
) -> windows::core::Result<windows::Data::Xml::Dom::XmlDocument> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::core::{HSTRING, h};

    let doc = XmlDocument::new()?;
    doc.LoadXml(h!(r#"<toast duration="short">
            <visual><binding template="ToastGeneric"><text id="1"/><text id="2"/></binding></visual>
            <audio silent="true"/>
        </toast>"#))?;
    let text = doc.GetElementsByTagName(h!("text"))?;
    for (index, value) in [(0, title), (1, body)] {
        let node = doc.CreateTextNode(&HSTRING::from(value))?;
        text.Item(index)?.AppendChild(&node)?;
    }
    Ok(doc)
}

#[cfg(all(test, windows))]
mod tests {
    use super::toast_content;
    use windows::core::h;

    #[test]
    fn windows_toast_treats_notification_text_as_literal() {
        let content = toast_content("Quack & friends", "<task> done").expect("toast XML");
        let texts = content
            .GetElementsByTagName(h!("text"))
            .expect("text nodes");
        for (i, expected) in [(0, "Quack & friends"), (1, "<task> done")] {
            let text = texts
                .Item(i)
                .expect("text element")
                .InnerText()
                .expect("text");
            assert_eq!(text.to_string_lossy(), expected);
        }
    }
}
