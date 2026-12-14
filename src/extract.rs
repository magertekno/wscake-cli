//! Ubah protobuf WhatsApp menjadi bentuk yang bisa ditampilkan.

use crate::model::*;
use whatsapp_rust::proto_helpers::MessageExt;
use whatsapp_rust::wacore::download::Downloadable;
use whatsapp_rust::waproto::whatsapp as wa;

/// Apa yang harus dilakukan terhadap sebuah pesan masuk.
#[derive(Debug)]
pub enum Action {
    New(Box<Body>),
    React {
        id: String,
        emoji: String,
    },
    Edit {
        id: String,
        text: String,
    },
    Revoke {
        id: String,
    },
    Ephemeral(u32),
    /// Pesan sementara yang disimpan oleh salah satu pihak.
    Keep {
        id: String,
    },
    Ignore,
}

#[derive(Debug, Default)]
pub struct Body {
    pub kind: Kind,
    pub text: String,
    pub detail: String,
    pub thumb: Option<Vec<u8>>,
    pub quote: Option<Quote>,
    pub forwarded: bool,
    /// Detik sampai pesan ini menghilang; 0 berarti tetap.
    pub expiration: u32,
}

fn join(parts: &[String]) -> String {
    let parts: Vec<_> = parts
        .iter()
        .filter(|p| !p.is_empty())
        .map(String::as_str)
        .collect();
    parts.join(" · ")
}

fn size(n: Option<u64>) -> String {
    n.map(human_size).unwrap_or_default()
}

pub fn read(message: &wa::Message) -> Action {
    use wa::message::protocol_message::Type;
    let m = message.get_base_message();

    if let Some(p) = m.protocol_message.as_option() {
        let id = p
            .key
            .as_option()
            .and_then(|k| k.id.clone())
            .unwrap_or_default();
        return match p.r#type {
            Some(Type::REVOKE) => Action::Revoke { id },
            Some(Type::MESSAGE_EDIT) => match p.edited_message.as_option() {
                Some(e) => Action::Edit {
                    id,
                    text: plain_text(e),
                },
                None => Action::Ignore,
            },
            Some(Type::EPHEMERAL_SETTING) => Action::Ephemeral(p.ephemeral_expiration.unwrap_or(0)),
            _ => Action::Ignore,
        };
    }
    if let Some(r) = m.reaction_message.as_option() {
        return Action::React {
            id: r
                .key
                .as_option()
                .and_then(|k| k.id.clone())
                .unwrap_or_default(),
            emoji: clean_line(r.text.as_deref().unwrap_or_default()),
        };
    }

    if let Some(k) = m.keep_in_chat_message.as_option() {
        let id = k.key.as_option().and_then(|k| k.id.clone());
        return match (k.keep_type, id) {
            (Some(wa::KeepType::KEEP_FOR_ALL), Some(id)) => Action::Keep { id },
            _ => Action::Ignore,
        };
    }

    let mut b = Body {
        text: plain_text(m),
        ..Default::default()
    };
    if let Some(i) = m.image_message.as_option() {
        b.kind = Kind::Image;
        b.detail = size(i.file_length);
        b.thumb = i.jpeg_thumbnail.as_ref().map(|t| t.to_vec());
    } else if let Some(v) = m.video_message.as_option() {
        b.kind = Kind::Video;
        b.detail = join(&[
            v.seconds.map(human_secs).unwrap_or_default(),
            size(v.file_length),
        ]);
        b.thumb = v.jpeg_thumbnail.as_ref().map(|t| t.to_vec());
    } else if let Some(a) = m.audio_message.as_option() {
        b.kind = if a.ptt.unwrap_or(false) {
            Kind::Voice
        } else {
            Kind::Audio
        };
        b.detail = a.seconds.map(human_secs).unwrap_or_default();
    } else if let Some(d) = m.document_message.as_option() {
        b.kind = Kind::Document;
        let name = d
            .file_name
            .as_deref()
            .or(d.title.as_deref())
            .unwrap_or(tr!("berkas"));
        b.detail = join(&[clean_line(name), size(d.file_length)]);
        b.thumb = d.jpeg_thumbnail.as_ref().map(|t| t.to_vec());
    } else if m.sticker_message.is_set() {
        b.kind = Kind::Sticker;
    } else if let Some(c) = m.contact_message.as_option() {
        b.kind = Kind::Contact;
        b.text = clean_line(c.display_name.as_deref().unwrap_or(tr!("Tanpa nama")));
    } else if let Some(l) = m.location_message.as_option() {
        b.kind = Kind::Location;
        let place = clean_line(l.name.as_deref().or(l.address.as_deref()).unwrap_or(""));
        b.text = place;
        b.detail = format!(
            "https://maps.google.com/?q={:.5},{:.5}",
            l.degrees_latitude.unwrap_or(0.0),
            l.degrees_longitude.unwrap_or(0.0)
        );
    } else if let Some(p) = [
        &m.poll_creation_message,
        &m.poll_creation_message_v2,
        &m.poll_creation_message_v3,
        &m.poll_creation_message_v5,
    ]
    .iter()
    .find_map(|p| p.as_option())
    {
        b.kind = Kind::Poll;
        b.text = clean_line(p.name.as_deref().unwrap_or(tr!("Polling")));
        for o in &p.options {
            b.text.push_str("\n○ ");
            b.text
                .push_str(&clean_line(o.option_name.as_deref().unwrap_or("")));
        }
    } else if let Some(e) = m.event_message.as_option() {
        b.kind = Kind::Event;
        b.text = clean_line(e.name.as_deref().unwrap_or(""));
        if let Some(about) = &e.description {
            b.text.push('\n');
            b.text.push_str(&clean(about));
        }
        let place = e.location.as_option().and_then(|l| l.name.as_deref());
        b.detail = join(&[
            e.start_time
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|t| {
                    t.with_timezone(&chrono::Local)
                        .format("%d/%m/%Y %H:%M")
                        .to_string()
                })
                .unwrap_or_default(),
            clean_line(place.unwrap_or("")),
        ]);
    } else if let Some((text, buttons)) = interactive(m) {
        b.kind = if buttons.is_empty() {
            Kind::Text
        } else {
            Kind::Buttons
        };
        b.text = text;
        for label in buttons.iter().filter(|l| !l.is_empty()) {
            b.text.push_str("\n▭ ");
            b.text.push_str(label);
        }
        b.text = b.text.trim().to_string();
    } else if b.text.is_empty() {
        // Kunci grup, suara polling, dan pesan teknis lain tidak perlu tampil.
        let mut rest = m.clone();
        rest.message_context_info.take();
        rest.sender_key_distribution_message.take();
        let silent = rest == wa::Message::default()
            || m.poll_update_message.is_set()
            || m.enc_reaction_message.is_set()
            || m.pin_in_chat_message.is_set()
            || m.album_message.is_set();
        if silent {
            return Action::Ignore;
        }
        b.kind = Kind::Unsupported;
    }

    if let Some(ctx) = m.context_info() {
        b.forwarded = ctx.is_forwarded.unwrap_or(false);
        b.expiration = ctx.expiration.unwrap_or(0);
        if let (Some(id), Some(q)) = (&ctx.stanza_id, ctx.quoted_message.as_option()) {
            let text = match read_shallow(q) {
                Some((kind, text, detail)) => summary(kind, &text, &detail),
                None => String::new(),
            };
            b.quote = Some(Quote {
                id: id.clone(),
                sender: ctx.participant.clone().unwrap_or_default(),
                text,
            });
        }
    }
    Action::New(Box::new(b))
}

/// Pesan bertombol, daftar, templat, dan jawabannya: teks, lalu label tombolnya.
fn interactive(m: &wa::Message) -> Option<(String, Vec<String>)> {
    use wa::message::buttons_response_message::Response;
    use wa::message::interactive_message::InteractiveMessage as Payload;
    use wa::message::interactive_response_message::InteractiveResponseMessage as Answer;
    use wa::message::template_message::Format;

    let body = |parts: &[Option<&str>]| {
        let parts: Vec<_> = parts
            .iter()
            .flatten()
            .map(|p| clean(p))
            .filter(|p| !p.trim().is_empty())
            .collect();
        parts.join("\n")
    };
    let template = m.template_message.as_option();
    let inner = template.and_then(|t| match &t.format {
        Some(Format::InteractiveMessageTemplate(i)) => Some(&**i),
        _ => None,
    });
    if let Some(i) = m.interactive_message.as_option().or(inner) {
        let text = body(&[
            i.header.as_option().and_then(|h| h.title.as_deref()),
            i.body.as_option().and_then(|b| b.text.as_deref()),
            i.footer.as_option().and_then(|f| f.text.as_deref()),
        ]);
        let flow = |p: &Option<Payload>| match p {
            Some(Payload::NativeFlowMessage(n)) => n
                .buttons
                .iter()
                .flat_map(|b| {
                    native_button(
                        b.name.as_deref().unwrap_or(""),
                        b.button_params_json.as_deref().unwrap_or(""),
                    )
                })
                .collect(),
            _ => vec![],
        };
        let mut buttons: Vec<String> = flow(&i.interactive_message);
        if let Some(Payload::CarouselMessage(c)) = &i.interactive_message {
            for card in &c.cards {
                let about = card.body.as_option().and_then(|b| b.text.as_deref());
                buttons.push(clean_line(about.unwrap_or("")));
                buttons.extend(flow(&card.interactive_message));
            }
        }
        return Some((text, buttons));
    }
    let hydrated = template.and_then(|t| match &t.format {
        Some(Format::HydratedFourRowTemplate(h)) => Some(&**h),
        _ => t.hydrated_template.as_option(),
    });
    if let Some(h) = hydrated {
        use wa::hydrated_template_button::HydratedButton as B;
        let labels = h.hydrated_buttons.iter().map(|b| match &b.hydrated_button {
            Some(B::QuickReplyButton(q)) => clean_line(q.display_text.as_deref().unwrap_or("")),
            Some(B::UrlButton(u)) => join(&[
                clean_line(u.display_text.as_deref().unwrap_or("")),
                clean_line(u.url.as_deref().unwrap_or("")),
            ]),
            Some(B::CallButton(c)) => join(&[
                clean_line(c.display_text.as_deref().unwrap_or("")),
                clean_line(c.phone_number.as_deref().unwrap_or("")),
            ]),
            _ => String::new(),
        });
        let text = body(&[
            h.hydrated_content_text.as_deref(),
            h.hydrated_footer_text.as_deref(),
        ]);
        return Some((text, labels.collect()));
    }
    if let Some(x) = m.buttons_message.as_option() {
        let labels = x.buttons.iter().map(|b| {
            let t = b.button_text.as_option();
            clean_line(t.and_then(|t| t.display_text.as_deref()).unwrap_or(""))
        });
        let text = body(&[x.content_text.as_deref(), x.footer_text.as_deref()]);
        return Some((text, labels.collect()));
    }
    if let Some(l) = m.list_message.as_option() {
        let rows = l.sections.iter().flat_map(|s| &s.rows).map(|r| {
            join(&[
                clean_line(r.title.as_deref().unwrap_or("")),
                clean_line(r.description.as_deref().unwrap_or("")),
            ])
        });
        let text = body(&[
            l.title.as_deref(),
            l.description.as_deref(),
            l.footer_text.as_deref(),
        ]);
        return Some((text, rows.collect()));
    }
    // Jawaban atas tombol cukup tampil sebagai teks biasa.
    let answer = if let Some(r) = m.buttons_response_message.as_option() {
        match &r.response {
            Some(Response::SelectedDisplayText(t)) => Some(t.as_str()),
            _ => r.selected_button_id.as_deref(),
        }
    } else if let Some(r) = m.list_response_message.as_option() {
        r.title.as_deref()
    } else if let Some(r) = m.template_button_reply_message.as_option() {
        r.selected_display_text.as_deref()
    } else if let Some(r) = m.interactive_response_message.as_option() {
        let text = r.body.as_option().and_then(|b| b.text.as_deref());
        text.or(match &r.interactive_response_message {
            Some(Answer::NativeFlowResponseMessage(n)) => n.name.as_deref(),
            _ => None,
        })
    } else {
        None
    };
    answer.map(|a| (clean(a), vec![]))
}

/// Label tombol native flow; tujuan tautan dan kodenya ikut ditampilkan.
fn native_button(name: &str, params: &str) -> Vec<String> {
    let v: serde_json::Value = serde_json::from_str(params).unwrap_or_default();
    let get = |v: &serde_json::Value, k: &str| clean_line(v[k].as_str().unwrap_or(""));
    if name == "single_select" {
        let rows = v["sections"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|s| s["rows"].as_array().into_iter().flatten())
            .map(|r| join(&[get(r, "title"), get(r, "description")]));
        return rows.collect();
    }
    let extra = match name {
        "cta_url" => get(&v, "url"),
        "cta_copy" => get(&v, "copy_code"),
        "cta_call" => get(&v, "phone_number"),
        _ => String::new(),
    };
    vec![join(&[get(&v, "display_text"), extra])]
}

/// Seperti `read`, tetapi tanpa menelusuri kutipan di dalam kutipan.
fn read_shallow(m: &wa::Message) -> Option<(Kind, String, String)> {
    match read(&m.prepare_for_quote()) {
        Action::New(b) => Some((b.kind, b.text, b.detail)),
        _ => None,
    }
}

fn plain_text(m: &wa::Message) -> String {
    let m = m.get_base_message();
    clean(
        m.text_content()
            .or_else(|| m.get_caption())
            .unwrap_or_default(),
    )
}

/// Nomor yang disebut di pesan, supaya `@62812…` bisa diganti nama.
pub fn mentions(message: &wa::Message) -> Vec<String> {
    message
        .get_base_message()
        .context_info()
        .map(|c| c.mentioned_jid.clone())
        .unwrap_or_default()
}

/// Bagian yang bisa diunduh, beserta ekstensi berkas yang cocok.
pub fn media(message: &wa::Message) -> Option<(&dyn Downloadable, String)> {
    let m = message.get_base_message();
    let ext = |mime: &Option<String>, fallback: &str| {
        let mime = mime
            .as_deref()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        match mime {
            "image/jpeg" => "jpg".into(),
            "audio/ogg" => "ogg".into(),
            "video/mp4" => "mp4".into(),
            "" => fallback.to_string(),
            other => mime_guess::get_mime_extensions_str(other)
                .and_then(|e| e.first())
                .map_or_else(|| fallback.to_string(), |e| e.to_string()),
        }
    };
    if let Some(i) = m.image_message.as_option() {
        Some((i, ext(&i.mimetype, "jpg")))
    } else if let Some(v) = m.video_message.as_option() {
        Some((v, ext(&v.mimetype, "mp4")))
    } else if let Some(a) = m.audio_message.as_option() {
        Some((a, ext(&a.mimetype, "ogg")))
    } else if let Some(s) = m.sticker_message.as_option() {
        Some((s, ext(&s.mimetype, "webp")))
    } else if let Some(d) = m.document_message.as_option() {
        Some((d, ext(&d.mimetype, "bin")))
    } else {
        None
    }
}

/// Nama berkas aman. Nama asli datang dari pengirim, jadi buang folder dan simbolnya.
pub fn safe_name(id: &str, original: Option<&str>, ext: &str) -> String {
    let keep = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_alphanumeric() || "-_. ".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    let short: String = keep(id).chars().filter(|c| *c != '.').take(12).collect();
    match original.map(|o| keep(o.rsplit(['/', '\\']).next().unwrap_or(o))) {
        Some(n) if !n.trim_matches(['.', ' ']).is_empty() => {
            let n: String = n.trim_matches(['.', ' ']).to_string();
            let skip = n.chars().count().saturating_sub(80);
            format!("{short}-{}", n.chars().skip(skip).collect::<String>())
        }
        _ => format!("{short}.{}", keep(ext)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use whatsapp_rust::proto_helpers::MessageBuilderExt;
    use whatsapp_rust::protobuf::MessageField;

    #[test]
    fn text_and_quote() {
        let mut ctx = wa::ContextInfo::default();
        ctx.stanza_id = Some("Q".into());
        ctx.participant = Some("1@s.whatsapp.net".into());
        ctx.quoted_message = MessageField::some(wa::Message::text("asal"));
        let Action::New(b) = read(&wa::Message::text_with_context("jawab", ctx)) else {
            panic!("harus pesan baru");
        };
        assert_eq!(b.text, "jawab");
        assert_eq!(b.quote.unwrap().text, "asal");
    }

    #[test]
    fn revoke_edit_and_reaction() {
        let key = || {
            let mut k = wa::MessageKey::default();
            k.id = Some("X".into());
            MessageField::some(k)
        };
        let wrap = |p: wa::message::ProtocolMessage| {
            let mut m = wa::Message::default();
            m.protocol_message = MessageField::some(p);
            m
        };
        let mut p = wa::message::ProtocolMessage::default();
        p.key = key();
        p.r#type = Some(wa::message::protocol_message::Type::REVOKE);
        assert!(matches!(read(&wrap(p.clone())), Action::Revoke { id } if id == "X"));
        p.r#type = Some(wa::message::protocol_message::Type::MESSAGE_EDIT);
        p.edited_message = MessageField::some(wa::Message::text("baru"));
        assert!(matches!(read(&wrap(p)), Action::Edit { text, .. } if text == "baru"));

        let mut r = wa::message::ReactionMessage::default();
        r.key = key();
        r.text = Some("👍".into());
        let mut m = wa::Message::default();
        m.reaction_message = MessageField::some(r);
        assert!(matches!(read(&m), Action::React { emoji, .. } if emoji == "👍"));
    }

    #[test]
    fn media_body() {
        let mut d = wa::message::DocumentMessage::default();
        d.file_name = Some("laporan.pdf".into());
        d.file_length = Some(2048);
        d.mimetype = Some("application/pdf".into());
        let mut m = wa::Message::default();
        m.document_message = MessageField::some(d);
        let Action::New(b) = read(&m) else { panic!() };
        assert_eq!(
            (b.kind, b.detail.as_str()),
            (Kind::Document, "laporan.pdf · 2 KB")
        );
        assert_eq!(media(&m).unwrap().1, "pdf");
        assert!(matches!(read(&wa::Message::default()), Action::Ignore));
    }

    #[test]
    fn file_names_cannot_escape() {
        assert_eq!(
            safe_name("ABC", Some("../../etc/passwd"), "bin"),
            "ABC-passwd"
        );
        assert_eq!(safe_name("AB/C", Some(".."), "jpg"), "AB_C.jpg");
        assert_eq!(safe_name("ABC", None, "jpg"), "ABC.jpg");
    }
}
