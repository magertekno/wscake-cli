//! Pesan khusus: polling, acara, dan pesan bertombol yang masih eksperimental.

use crate::app::normalize_phone;
use chrono::{Local, NaiveDateTime, TimeZone};
use serde_json::json;
use whatsapp_rust::protobuf::MessageField;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::waproto::whatsapp::message::interactive_message::native_flow_message::NativeFlowButton;
use whatsapp_rust::waproto::whatsapp::message::{self, interactive_message as im};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Special {
    Poll,
    Event,
    Reply,
    Link,
    Code,
    Call,
    List,
}

impl Special {
    pub const ALL: [Special; 7] = [
        Special::Poll,
        Special::Event,
        Special::Reply,
        Special::Link,
        Special::Code,
        Special::Call,
        Special::List,
    ];

    /// Pesan bertombol resminya hanya untuk akun bisnis.
    pub fn experimental(self) -> bool {
        !matches!(self, Special::Poll | Special::Event)
    }

    pub fn label(self) -> &'static str {
        match self {
            Special::Poll => tr!("Polling"),
            Special::Event => tr!("Acara"),
            Special::Reply => tr!("Tombol balasan cepat"),
            Special::Link => tr!("Tombol tautan"),
            Special::Code => tr!("Tombol salin kode"),
            Special::Call => tr!("Tombol telepon"),
            Special::List => tr!("Daftar pilihan"),
        }
    }

    /// Nama isian dan contohnya.
    pub fn fields(self) -> Vec<(&'static str, &'static str)> {
        let body = (tr!("Isi pesan"), tr!("Yang dibaca penerima"));
        let foot = (tr!("Catatan kaki"), tr!("Boleh kosong"));
        let label = (tr!("Tulisan tombol"), tr!("Misalnya: Buka situs"));
        match self {
            Special::Poll => vec![
                (tr!("Pertanyaan"), tr!("Misalnya: Kumpul jam berapa?")),
                (tr!("Pilihan"), tr!("Pisahkan dengan |")),
                (tr!("Boleh pilih berapa"), "1"),
            ],
            Special::Event => vec![
                (tr!("Nama acara"), tr!("Misalnya: Piknik")),
                (tr!("Waktu mulai"), "2027-01-31 19:00"),
                (tr!("Tempat"), tr!("Boleh kosong")),
                (tr!("Keterangan"), tr!("Boleh kosong")),
            ],
            Special::Reply => vec![body, foot, (tr!("Tombol"), tr!("Pisahkan dengan |"))],
            Special::Link => vec![body, foot, label, (tr!("Alamat"), "https://")],
            Special::Code => vec![
                body,
                foot,
                label,
                (tr!("Kode"), tr!("Yang disalin penerima")),
            ],
            Special::Call => vec![body, foot, label, (tr!("Nomor"), "0812 3456 7890")],
            Special::List => vec![
                body,
                foot,
                label,
                (tr!("Pilihan"), tr!("Judul: keterangan, pisahkan dengan |")),
            ],
        }
    }

    /// Susun pesannya, atau jelaskan isian mana yang kurang.
    pub fn build(self, values: &[String]) -> Result<wa::Message, String> {
        let v = |i: usize| values.get(i).map_or("", |s| s.trim()).to_string();
        let names = self.fields();
        let need = |i: usize| {
            let s = v(i);
            if s.is_empty() {
                Err(tr!("{} belum diisi.", names[i].0))
            } else {
                Ok(s)
            }
        };
        let list = |i: usize, least: usize, most: usize| {
            let mut all: Vec<String> = vec![];
            for part in need(i)?.split('|').map(str::trim) {
                if !part.is_empty() && !all.iter().any(|a| a == part) {
                    all.push(part.into());
                }
            }
            if (least..=most).contains(&all.len()) {
                Ok(all)
            } else {
                Err(tr!("{} harus {} sampai {} buah.", names[i].0, least, most))
            }
        };
        let button = |name: &str, params: serde_json::Value| {
            let mut b = NativeFlowButton::default();
            b.name = Some(name.into());
            b.button_params_json = Some(params.to_string());
            b
        };
        let buttons = match self {
            Special::Poll => {
                let options = list(1, 2, 12)?;
                let most = match v(2).as_str() {
                    "" => 1,
                    n => n
                        .parse::<u32>()
                        .ok()
                        .filter(|n| (1..=options.len() as u32).contains(n))
                        .ok_or_else(|| {
                            tr!("{} harus {} sampai {}.", names[2].0, 1, options.len())
                        })?,
                };
                return Ok(poll(&need(0)?, options, most));
            }
            Special::Event => return event(&need(0)?, &need(1)?, &v(2), &v(3)),
            Special::Reply => list(2, 1, 10)?
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    button(
                        "quick_reply",
                        json!({"display_text": b, "id": format!("wscake-{i}")}),
                    )
                })
                .collect(),
            Special::Link => {
                let url = need(3)?;
                let host = url
                    .strip_prefix("https://")
                    .or_else(|| url.strip_prefix("http://"));
                if host.is_none_or(str::is_empty) || url.contains(char::is_whitespace) {
                    return Err(tr!("Alamat harus diawali https://").into());
                }
                vec![button(
                    "cta_url",
                    json!({"display_text": need(2)?, "url": url, "merchant_url": url}),
                )]
            }
            Special::Code => vec![button(
                "cta_copy",
                json!({"display_text": need(2)?, "copy_code": need(3)?}),
            )],
            Special::Call => {
                let phone = normalize_phone(&need(3)?)
                    .ok_or(tr!("Nomornya belum lengkap. Contoh: 0812 3456 7890"))?;
                vec![button(
                    "cta_call",
                    json!({"display_text": need(2)?, "phone_number": format!("+{phone}")}),
                )]
            }
            Special::List => {
                let rows: Vec<_> = list(3, 1, 10)?
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let (title, about) = r.split_once(':').unwrap_or((r, ""));
                        json!({"header": "", "title": title.trim(),
                               "description": about.trim(), "id": format!("wscake-{i}")})
                    })
                    .collect();
                vec![button(
                    "single_select",
                    json!({"title": need(2)?, "sections": [{"title": "", "rows": rows}]}),
                )]
            }
        };
        Ok(flow(need(0)?, v(1), buttons))
    }
}

fn flow(text: String, foot: String, buttons: Vec<NativeFlowButton>) -> wa::Message {
    let mut n = im::NativeFlowMessage::default();
    (n.buttons, n.message_version) = (buttons, Some(1));
    let mut i = message::InteractiveMessage::default();
    let mut body = im::Body::default();
    body.text = Some(text);
    i.body = MessageField::some(body);
    if !foot.is_empty() {
        let mut f = im::Footer::default();
        f.text = Some(foot);
        i.footer = MessageField::some(f);
    }
    i.interactive_message = Some(im::InteractiveMessage::NativeFlowMessage(Box::new(n)));
    let mut m = wa::Message::default();
    m.interactive_message = MessageField::some(i);
    m
}

/// Penerima memakai rahasia ini untuk mengenkripsi suara dan jawaban mereka.
fn with_secret(mut m: wa::Message) -> wa::Message {
    let mut secret = [0u8; 32];
    getrandom::fill(&mut secret).expect("sumber acak sistem");
    let mut info = wa::MessageContextInfo::default();
    info.message_secret = Some(secret.to_vec());
    m.message_context_info = MessageField::some(info);
    m
}

fn poll(question: &str, options: Vec<String>, most: u32) -> wa::Message {
    let mut p = message::PollCreationMessage::default();
    p.name = Some(question.into());
    p.options = options
        .into_iter()
        .map(|o| {
            let mut x = message::poll_creation_message::Option::default();
            x.option_name = Some(o);
            x
        })
        .collect();
    p.selectable_options_count = Some(most);
    p.poll_content_type = Some(message::PollContentType::TEXT);
    let mut m = wa::Message::default();
    // Sama seperti WhatsApp Web: v3 untuk satu pilihan, v1 untuk banyak.
    if most == 1 {
        m.poll_creation_message_v3 = MessageField::some(p);
    } else {
        m.poll_creation_message = MessageField::some(p);
    }
    with_secret(m)
}

fn event(name: &str, start: &str, place: &str, about: &str) -> Result<wa::Message, String> {
    let when = ["%Y-%m-%d %H:%M", "%d/%m/%Y %H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(start, f).ok())
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .ok_or_else(|| tr!("Waktu ditulis seperti {}", "2027-01-31 19:00"))?;
    if when <= Local::now() {
        return Err(tr!("Waktu acara sudah lewat.").into());
    }
    let mut e = message::EventMessage::default();
    e.name = Some(name.into());
    e.start_time = Some(when.timestamp());
    e.description = (!about.is_empty()).then(|| about.into());
    if !place.is_empty() {
        let mut l = message::LocationMessage::default();
        l.name = Some(place.into());
        e.location = MessageField::some(l);
    }
    let mut m = wa::Message::default();
    m.event_message = MessageField::some(e);
    Ok(with_secret(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{Action, read};
    use crate::model::Kind;
    use whatsapp_rust::proto_helpers::MessageExt;

    fn made(s: Special, v: &[&str]) -> Result<(Kind, String), String> {
        let v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
        let mut m = s.build(&v)?;
        assert!(
            m.set_ephemeral_expiration(86_400),
            "{s:?} harus bisa bertimer"
        );
        match read(&m) {
            Action::New(b) => {
                assert_eq!(b.expiration, 86_400);
                Ok((b.kind, b.text))
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_kind_reads_back() {
        let (k, t) = made(Special::Reply, &["Jadi?", "wscake", "Ya | Tidak | Ya"]).unwrap();
        assert_eq!(
            (k, t.as_str()),
            (Kind::Buttons, "Jadi?\nwscake\n▭ Ya\n▭ Tidak")
        );
        let (_, t) = made(Special::Link, &["Lihat", "", "Buka", "https://a.id/x"]).unwrap();
        assert!(t.ends_with("▭ Buka · https://a.id/x"), "{t}");
        let (_, t) = made(Special::Code, &["Promo", "", "Salin", "KUE20"]).unwrap();
        assert!(t.contains("KUE20"));
        let (_, t) = made(Special::Call, &["Halo", "", "Telepon", "0812 3456 7890"]).unwrap();
        assert!(t.contains("+6281234567890"), "{t}");
        let (_, t) = made(
            Special::List,
            &["Menu", "", "Lihat", "Stroberi: manis | Matcha"],
        )
        .unwrap();
        assert!(t.ends_with("▭ Stroberi · manis\n▭ Matcha"), "{t}");
        let (k, t) = made(Special::Poll, &["Jam?", "7|8|9", "2"]).unwrap();
        assert_eq!((k, t.as_str()), (Kind::Poll, "Jam?\n○ 7\n○ 8\n○ 9"));
        let (k, _) = made(Special::Event, &["Piknik", "2099-01-01 10:00", "Taman", ""]).unwrap();
        assert_eq!(k, Kind::Event);
    }

    #[test]
    fn rejects_incomplete_forms() {
        assert!(made(Special::Reply, &["", "", "Ya"]).is_err());
        assert!(made(Special::Poll, &["Jam?", "7", ""]).is_err());
        assert!(made(Special::Poll, &["Jam?", "7|8", "3"]).is_err());
        assert!(made(Special::Link, &["a", "", "b", "javascript:x"]).is_err());
        assert!(made(Special::Event, &["a", "2001-01-01 10:00"]).is_err());
        assert!(made(Special::Event, &["a", "besok"]).is_err());
    }

    #[test]
    fn polls_carry_a_fresh_secret() {
        let v: Vec<String> = ["a", "b|c", ""].map(String::from).into();
        let secret = || {
            let m = Special::Poll.build(&v).unwrap();
            m.message_context_info
                .as_option()
                .unwrap()
                .message_secret
                .clone()
                .unwrap()
        };
        assert_eq!(secret().len(), 32);
        assert_ne!(secret(), secret());
    }
}
