//! Page translation through Microsoft's translator.

use parking_lot::Mutex;
use std::time::{Duration, Instant};

const HOME: &str = "https://cn.bing.com/translator?from=auto-detect&to=zh-Hans";
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
/// A single request is silently truncated past ~970 characters.
const CHUNK: usize = 900;

struct Token {
    key: String,
    token: String,
    ig: String,
    at: Instant,
}

static TOKEN: Mutex<Option<Token>> = Mutex::new(None);
static CLIENT: Mutex<Option<reqwest::Client>> = Mutex::new(None);

/// Once the translate endpoint refuses a request with 401/403, the token in hand is not the
/// problem: the endpoint has decided to reject this caller, and every following batch would
/// be refused too. Sitting out for a while lets the backup engine answer at once instead of
/// paying for a doomed round trip per batch of every page.
const REFUSAL_COOLDOWN: Duration = Duration::from_secs(600);
static REFUSED_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Statuses that reject the caller as a whole, not just this one request.
fn refused(status: u16) -> bool {
    matches!(status, 401 | 403)
}

fn cooling_down() -> bool {
    match *REFUSED_UNTIL.lock() {
        Some(at) => at.elapsed() < REFUSAL_COOLDOWN,
        None => false,
    }
}

fn mark_refused() {
    // A fresh token is what the next attempt after the cooldown should present.
    *TOKEN.lock() = None;
    *REFUSED_UNTIL.lock() = Some(Instant::now());
}

fn client() -> Result<reqwest::Client, String> {
    let mut guard = CLIENT.lock();
    if let Some(held) = guard.as_ref() {
        return Ok(held.clone());
    }
    let built = crate::net::client_builder()
        .cookie_store(true)
        .timeout(Duration::from_secs(20))
        .user_agent(UA)
        .build()
        .map_err(|err| err.to_string())?;
    *guard = Some(built.clone());
    Ok(built)
}

/// Between two markers, the text after the marker up to the next quote.
fn between<'a>(hay: &'a str, marker: &str) -> Option<&'a str> {
    let start = hay.find(marker)? + marker.len();
    let rest = &hay[start..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

async fn token(client: &reqwest::Client) -> Option<Token> {
    {
        let guard = TOKEN.lock();
        if let Some(held) = guard.as_ref() {
            if held.at.elapsed() < Duration::from_secs(600) {
                return Some(Token {
                    key: held.key.clone(),
                    token: held.token.clone(),
                    ig: held.ig.clone(),
                    at: held.at,
                });
            }
        }
    }

    let body = client.get(HOME).send().await.ok()?.text().await.ok()?;
    let key = between(&body, "params_AbusePreventionHelper = [")?;
    let key = key.trim_end_matches(',').to_string();

    let token_marker = format!("params_AbusePreventionHelper = [{key},\"");
    let token = between(&body, &token_marker)?.to_string();
    let ig = between(&body, "IG:\"")?.to_string();

    if key.is_empty() || token.is_empty() || ig.is_empty() {
        return None;
    }
    let fresh = Token {
        key,
        token,
        ig,
        at: Instant::now(),
    };
    *TOKEN.lock() = Some(Token {
        key: fresh.key.clone(),
        token: fresh.token.clone(),
        ig: fresh.ig.clone(),
        at: fresh.at,
    });
    Some(fresh)
}

/// Chunks a list of strings into joined batches that respect the request limit.
fn batches(texts: &[String]) -> Vec<Vec<usize>> {
    let mut out = Vec::new();
    let mut current = Vec::new();
    let mut size = 0;

    for (index, text) in texts.iter().enumerate() {
        let len = text.chars().count() + 1;
        if len > CHUNK {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
                size = 0;
            }
            out.push(vec![index]);
            continue;
        }
        if size + len > CHUNK && !current.is_empty() {
            out.push(std::mem::take(&mut current));
            size = 0;
        }
        size += len;
        current.push(index);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

async fn translate_chunk(
    client: &reqwest::Client,
    token: &Token,
    joined: &str,
    to: &str,
) -> Result<String, String> {
    if cooling_down() {
        return Err("cooling down".to_string());
    }
    let url = format!(
        "https://cn.bing.com/ttranslatev3?isVertical=1&&IG={}&IID=translator.5028.1",
        token.ig
    );
    let response = client
        .post(&url)
        .header("Referer", "https://cn.bing.com/translator")
        .header("Origin", "https://cn.bing.com")
        .form(&[
            ("fromLang", "auto-detect"),
            ("text", joined),
            ("to", to),
            ("token", token.token.as_str()),
            ("key", token.key.as_str()),
        ])
        .send()
        .await
        .map_err(|err| err.to_string())?;

    // A refused request comes back with an empty body, and parsing that only says the JSON
    // was empty; keeping the status makes the log say what actually happened.
    if !response.status().is_success() {
        let status = response.status();
        if refused(status.as_u16()) && !cooling_down() {
            crate::logging::warn(&format!(
                "translator: primary engine refused with http {status}; sitting out for {} minutes",
                REFUSAL_COOLDOWN.as_secs() / 60
            ));
            mark_refused();
        }
        return Err(format!("http {status}"));
    }
    let body: serde_json::Value = response.json().await.map_err(|err| err.to_string())?;
    body.get(0)
        .and_then(|item| item.get("translations"))
        .and_then(|list| list.get(0))
        .and_then(|first| first.get("text"))
        .and_then(|text| text.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("unexpected answer: {body}"))
}

/// Splits a text longer than one request may carry into pieces within the limit, breaking
/// at whitespace when there is some in the second half of the window. Each piece carries
/// whether the cut it started after had whitespace, so the answers join back the same way.
fn split_long(text: &str) -> Vec<(&str, bool)> {
    let mut pieces = Vec::new();
    let mut rest = text;
    let mut spaced = false;
    while rest.chars().count() > CHUNK {
        let cut = rest
            .char_indices()
            .nth(CHUNK)
            .map(|(at, _)| at)
            .unwrap_or(rest.len());
        let mut split = cut;
        if let Some(space) = rest[..split].rfind(char::is_whitespace) {
            if rest[..space].chars().count() >= CHUNK / 2 {
                split = space;
            }
        }
        let raw_head = &rest[..split];
        let heading = raw_head.trim_end();
        let tail = &rest[split..];
        if !heading.is_empty() {
            pieces.push((heading, spaced));
        }
        spaced = raw_head.len() > heading.len() || tail.starts_with(char::is_whitespace);
        rest = tail.trim_start();
        if rest.is_empty() {
            return pieces;
        }
    }
    if !rest.is_empty() {
        pieces.push((rest, spaced));
    }
    pieces
}

/// Translates one text, splitting it when it is longer than one request may carry.
///
/// A single request is silently cut off past the limit, so sending a long paragraph whole
/// replaced it with the first part of its translation and dropped the rest.
async fn translate_one(
    client: &reqwest::Client,
    token: &Token,
    text: &str,
    to: &str,
) -> Result<String, String> {
    let pieces = split_long(text);
    let mut joined = String::new();
    for (index, (piece, spaced)) in pieces.iter().enumerate() {
        let answer = match translate_chunk(client, token, piece, to).await {
            Ok(answer) => answer,
            Err(err) => {
                // A refusal is logged once where it happens; the blocks that were already
                // in flight behind it see the cooldown and stay quiet.
                if !cooling_down() {
                    crate::logging::warn(&format!("translator chunk failed: {err}"));
                }
                return Err(err);
            }
        };
        if index > 0 && *spaced {
            joined.push(' ');
        }
        joined.push_str(answer.trim());
    }
    if joined.is_empty() {
        return Err("empty answer".to_string());
    }
    Ok(joined)
}

/// Warms the token and the cookie jar so the first click is not slow.
pub async fn warm() {
    if cooling_down() {
        return;
    }
    if let Ok(client) = client() {
        let _ = token(&client).await;
    }
}

/// One request per node, all at once: fewer round trips than batching.
async fn translate_many(
    client: &reqwest::Client,
    base: &Token,
    texts: &[String],
    to: &str,
) -> Vec<String> {
    let mut handles = Vec::new();
    for (index, text) in texts.iter().enumerate() {
        let client = client.clone();
        let token = Token {
            key: base.key.clone(),
            token: base.token.clone(),
            ig: base.ig.clone(),
            at: base.at,
        };
        let body = text.clone();
        let target = to.to_string();
        handles.push((
            index,
            tauri::async_runtime::spawn(async move {
                translate_one(&client, &token, &body, &target)
                    .await
                    .unwrap_or_default()
            }),
        ));
    }

    let mut out = vec![String::new(); texts.len()];
    for (index, handle) in handles {
        if let Ok(one) = handle.await {
            out[index] = one;
        }
    }
    out
}

/// Translates one string per slot; empty results mean "leave it alone".
///
/// `allow_fallback` gates the backup engines: they are other third parties receiving the
/// same text, so when the reader turns it off a failed Microsoft request returns nothing
/// instead of asking anyone else. Only the slots Microsoft left empty go further: resending
/// text it already translated would hand the same page to another service for no reason and
/// spend the backup's request budget on answers already held. The backup engine comes first
/// and MyMemory only sees what is still empty, so a working backup keeps the page with one
/// extra service.
pub async fn translate(texts: Vec<String>, to: &str, allow_fallback: bool) -> Vec<String> {
    let wanted = texts.len();
    let mut primary = translate_microsoft(texts.clone(), to).await;
    if wanted == 0 {
        return primary;
    }
    let mut missing = missing_slots(&primary);
    if missing.is_empty() {
        return primary;
    }
    if !allow_fallback {
        crate::logging::warn(&format!(
            "translator: {} of {wanted} blocks got no answer; fallback is off",
            missing.len()
        ));
        return primary;
    }

    if let Ok(client) = client() {
        crate::logging::info(&format!(
            "translator: asking the backup engine for {} of {wanted} blocks",
            missing.len()
        ));
        let ask: Vec<String> = missing.iter().map(|index| texts[*index].clone()).collect();
        let backup = translate_google(&client, &ask, to).await;
        let recovered = merge_missing(&mut primary, &missing, backup);
        crate::logging::info(&format!(
            "translator: backup engine recovered {recovered}/{}",
            missing.len()
        ));
        missing = missing_slots(&primary);
        if missing.is_empty() {
            return primary;
        }
    }

    crate::logging::warn(&format!(
        "translator: falling back to the secondary engine for {} of {wanted} blocks",
        missing.len()
    ));
    let ask: Vec<String> = missing.iter().map(|index| texts[*index].clone()).collect();
    let secondary = translate_fallback(ask, to).await;
    let recovered = merge_missing(&mut primary, &missing, secondary);
    crate::logging::info(&format!(
        "translator: fallback recovered {recovered}/{}",
        missing.len()
    ));
    primary
}

fn missing_slots(results: &[String]) -> Vec<usize> {
    results
        .iter()
        .enumerate()
        .filter(|(_, text)| text.is_empty())
        .map(|(index, _)| index)
        .collect()
}

/// How many texts one request to the backup engine may carry.
const GOOGLE_BATCH: usize = 40;

/// The backup engine's names for the target languages this app offers.
///
/// It knows `zh-CN` and `zh-TW` rather than the script codes Bing uses, and a regional code
/// mapped to the wrong one would answer in the wrong script.
fn google_target(to: &str) -> &str {
    match to {
        "zh" | "zh-Hans" => "zh-CN",
        "zh-Hant" | "zh-TW" => "zh-TW",
        other => other,
    }
}

/// Asks the backup engine for one batch; answers line up with the `q` values, empty on any
/// failure. Failures are logged here so a batch that drops out is visible in the log.
async fn google_batch(client: &reqwest::Client, url: &str, pieces: &[String]) -> Vec<String> {
    let form: Vec<(&str, &str)> = pieces.iter().map(|piece| ("q", piece.as_str())).collect();
    let response = match client.post(url).form(&form).send().await {
        Ok(response) => response,
        Err(err) => {
            crate::logging::warn(&format!("translator: backup engine unreachable: {err}"));
            return Vec::new();
        }
    };
    if !response.status().is_success() {
        crate::logging::warn(&format!(
            "translator: backup engine answered {}",
            response.status()
        ));
        return Vec::new();
    }
    let body: serde_json::Value = response.json().await.unwrap_or_default();
    let Some(items) = body.as_array() else {
        crate::logging::warn("translator: backup engine sent an unexpected answer");
        return Vec::new();
    };
    if items.len() != pieces.len() {
        crate::logging::warn(&format!(
            "translator: backup engine answered {} for {} blocks",
            items.len(),
            pieces.len()
        ));
        return Vec::new();
    }
    items
        .iter()
        .map(|item| {
            item.get(0)
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .collect()
}

/// Translates the slots Microsoft left empty through Google's free endpoint.
///
/// One request carries many `q` values and answers one entry per value in order, so a whole
/// page costs a handful of requests. The batches run side by side: they do not depend on
/// each other, and waiting for them one after another made a long page take a second per
/// batch. Each text is split the same way the primary engine splits it, and the answers are
/// put back together with the separator the cut stood for.
async fn translate_google(client: &reqwest::Client, texts: &[String], to: &str) -> Vec<String> {
    let mut out = vec![String::new(); texts.len()];
    let mut plan: Vec<(usize, &str, bool)> = Vec::new();
    for (slot, text) in texts.iter().enumerate() {
        for (piece, spaced) in split_long(text) {
            plan.push((slot, piece, spaced));
        }
    }
    if plan.is_empty() {
        return out;
    }

    let target = google_target(to);
    let url =
        format!("https://translate.googleapis.com/translate_a/t?client=gtx&sl=auto&tl={target}");
    let mut handles = Vec::new();
    for start in (0..plan.len()).step_by(GOOGLE_BATCH) {
        let end = (start + GOOGLE_BATCH).min(plan.len());
        let pieces: Vec<String> = plan[start..end]
            .iter()
            .map(|(_, piece, _)| (*piece).to_string())
            .collect();
        let client = client.clone();
        let url = url.clone();
        handles.push((
            start,
            pieces.len(),
            tauri::async_runtime::spawn(async move { google_batch(&client, &url, &pieces).await }),
        ));
    }
    let mut answers = vec![String::new(); plan.len()];
    for (start, expected, handle) in handles {
        let Ok(batch) = handle.await else { continue };
        if batch.len() != expected {
            continue;
        }
        for (offset, answer) in batch.into_iter().enumerate() {
            answers[start + offset] = answer;
        }
    }

    for (index, (slot, _, spaced)) in plan.iter().enumerate() {
        let answer = answers[index].as_str();
        if answer.is_empty() {
            continue;
        }
        if !out[*slot].is_empty() && *spaced {
            out[*slot].push(' ');
        }
        out[*slot].push_str(answer);
    }
    out
}

/// Puts the secondary engine's answers into the slots the primary engine left empty.
///
/// Returns how many slots it filled. `missing` and `secondary` line up by position: the
/// former holds the original slot of each text handed to the secondary engine, in order.
fn merge_missing(primary: &mut [String], missing: &[usize], secondary: Vec<String>) -> usize {
    let mut recovered = 0;
    for (slot, answer) in missing.iter().copied().zip(secondary) {
        if !answer.is_empty() {
            primary[slot] = answer;
            recovered += 1;
        }
    }
    recovered
}

async fn translate_microsoft(texts: Vec<String>, to: &str) -> Vec<String> {
    let mut out = vec![String::new(); texts.len()];
    let Ok(client) = client() else {
        return out;
    };
    if cooling_down() {
        return out;
    }
    let Some(first) = token(&client).await else {
        crate::logging::warn("translator: no token");
        return out;
    };

    if texts.len() <= 12 {
        return translate_many(&client, &first, &texts, to).await;
    }

    for group in batches(&texts) {
        // The first refusal marks the engine as refused; the remaining batches would be
        // rejected the same way, so stop here and let the backup engine take them.
        if cooling_down() {
            break;
        }
        if group.len() == 1 {
            let only = &texts[group[0]];
            if let Ok(text) = translate_one(&client, &first, only, to).await {
                out[group[0]] = text;
            }
            continue;
        }

        let joined = group
            .iter()
            .map(|index| texts[*index].as_str())
            .collect::<Vec<_>>()
            .join("\n");

        match translate_chunk(&client, &first, &joined, to).await {
            Ok(translated) => {
                let parts: Vec<&str> = translated.split('\n').collect();
                if parts.len() == group.len() {
                    for (slot, part) in group.iter().zip(parts) {
                        out[*slot] = part.trim().to_string();
                    }
                } else {
                    for index in group {
                        let text = &texts[index];
                        if let Ok(one) = translate_one(&client, &first, text, to).await {
                            out[index] = one;
                        }
                    }
                }
            }
            Err(err) => {
                // A refusal already warned once where it was detected.
                if !cooling_down() {
                    crate::logging::warn(&format!("translator chunk failed: {err}"));
                }
            }
        }
    }

    out
}

/// Script based language guess; MyMemory refuses an "auto" source language.
///
/// Kana and hangul win over the Han characters they borrow, because a Japanese or Korean
/// sentence mixing in Han would otherwise be sent as Chinese. Han on its own is Chinese;
/// refusing it used to skip every Chinese source, which made the fallback useless for the
/// pages this app mostly translates.
fn guess_source(text: &str) -> Option<&'static str> {
    let mut latin = 0;
    let mut han = false;
    let mut kana = false;
    let mut hangul = false;
    let mut cyrillic = false;
    let mut arabic = false;
    for ch in text.chars() {
        match ch {
            '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' => han = true,
            '\u{3040}'..='\u{30FF}' => kana = true,
            '\u{AC00}'..='\u{D7AF}' => hangul = true,
            '\u{0400}'..='\u{04FF}' => cyrillic = true,
            '\u{0600}'..='\u{06FF}' => arabic = true,
            _ => {
                if ch.is_ascii_alphabetic() {
                    latin += 1;
                }
            }
        }
    }
    if kana {
        return Some("ja");
    }
    if hangul {
        return Some("ko");
    }
    if cyrillic {
        return Some("ru");
    }
    if arabic {
        return Some("ar");
    }
    if han {
        return Some("zh-CN");
    }
    if latin == 0 {
        return None;
    }
    Some("en")
}

/// MyMemory does not know Bing's script codes: `zh-Hans` is refused, and a traditional
/// target mapped to `zh-CN` would come back in the wrong script.
fn fallback_target(to: &str) -> &str {
    if to == "zh-Hant" || to == "zh-TW" {
        "zh-TW"
    } else if to.starts_with("zh") {
        "zh-CN"
    } else {
        to
    }
}

/// Whether an answer from the secondary engine is a message about the service itself.
///
/// MyMemory reports some failures (the same source and target, an invalid pair, a query
/// over its limit) as an ordinary answer whose `translatedText` is an English explanation.
/// Writing that explanation into the page is worse than leaving the original sentence, so
/// anything that speaks for the service is refused.
fn speaks_for_service(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    let markers = [
        "MYMEMORY WARNING",
        "PLEASE SELECT TWO DISTINCT LANGUAGES",
        "INVALID LANGUAGE PAIR",
        "QUERY LENGTH LIMIT",
        "NO QUERY SPECIFIED",
    ];
    markers.iter().any(|marker| text.contains(marker))
}

/// Whether an answer from the secondary engine is a translation and not a message about
/// the service itself.
fn fallback_answer<'a>(trimmed: &str, answer: &'a str) -> Option<&'a str> {
    let text = answer.trim();
    if speaks_for_service(text) || text == trimmed {
        return None;
    }
    Some(text)
}

/// The secondary engine refuses a query over roughly 500 bytes; this leaves room for the
/// url encoding around it.
const FALLBACK_QUERY_BYTES: usize = 450;

/// Splits a text into queries the secondary engine accepts, keeping to word boundaries
/// when there is whitespace to break on. Each piece carries whether the cut it started
/// after had whitespace, so the answers can be joined back with the same separator.
fn fallback_pieces(text: &str) -> Vec<(&str, bool)> {
    let mut pieces = Vec::new();
    let mut rest = text;
    let mut spaced = false;
    while rest.len() > FALLBACK_QUERY_BYTES {
        let mut cut = FALLBACK_QUERY_BYTES;
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if let Some(space) = rest[..cut].rfind(char::is_whitespace) {
            if space >= cut / 2 {
                cut = space;
            }
        }
        let raw_head = &rest[..cut];
        let heading = raw_head.trim_end();
        let tail = &rest[cut..];
        if !heading.is_empty() {
            pieces.push((heading, spaced));
        }
        spaced = raw_head.len() > heading.len() || tail.starts_with(char::is_whitespace);
        rest = tail.trim_start();
        if rest.is_empty() {
            return pieces;
        }
    }
    if !rest.is_empty() {
        pieces.push((rest, spaced));
    }
    pieces
}

/// What one request to the secondary engine produced.
enum FallbackAsk {
    Answer(String),
    Quota,
    Error,
}

async fn ask_fallback(
    client: &reqwest::Client,
    text: &str,
    source: &str,
    target: &str,
) -> FallbackAsk {
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair={source}|{target}",
        crate::permissions::encode(text)
    );
    let Ok(response) = client.get(&url).send().await else {
        return FallbackAsk::Error;
    };
    let body: serde_json::Value = response.json().await.unwrap_or_default();
    let status = body
        .get("responseStatus")
        .and_then(|value| value.as_u64())
        .unwrap_or(200);
    if status == 429 {
        return FallbackAsk::Quota;
    }
    if status != 200 {
        crate::logging::warn(&format!("translator: secondary engine answered {status}"));
        return FallbackAsk::Error;
    }
    let translated = body
        .get("responseData")
        .and_then(|data| data.get("translatedText"))
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    if translated.contains("MYMEMORY WARNING") {
        return FallbackAsk::Quota;
    }
    let answer = translated.trim();
    if speaks_for_service(answer) {
        return FallbackAsk::Error;
    }
    FallbackAsk::Answer(answer.to_string())
}

async fn translate_fallback(texts: Vec<String>, to: &str) -> Vec<String> {
    let mut out = vec![String::new(); texts.len()];
    let Ok(client) = client() else {
        return out;
    };
    let target = fallback_target(to);
    let mut budget = 3200usize;

    for (index, text) in texts.iter().enumerate() {
        let trimmed = text.trim();
        if trimmed.len() < 2 || budget < trimmed.len() {
            continue;
        }
        let Some(source) = guess_source(trimmed) else {
            continue;
        };
        // Asking the engine to translate a language into itself only earns a refusal.
        if source.eq_ignore_ascii_case(target) {
            continue;
        }
        budget -= trimmed.len();

        let pieces = fallback_pieces(trimmed);
        let mut joined = String::new();
        let mut failed = false;
        let mut quota = false;
        for (position, (piece, spaced)) in pieces.iter().enumerate() {
            match ask_fallback(&client, piece, source, target).await {
                FallbackAsk::Answer(answer) => {
                    if position > 0 && *spaced {
                        joined.push(' ');
                    }
                    joined.push_str(&answer);
                }
                FallbackAsk::Quota => {
                    quota = true;
                    failed = true;
                    break;
                }
                FallbackAsk::Error => {
                    failed = true;
                    break;
                }
            }
        }
        if quota {
            crate::logging::warn("translator: secondary engine quota reached");
            break;
        }
        if failed {
            continue;
        }
        if let Some(answer) = fallback_answer(trimmed, &joined) {
            out[index] = answer.to_string();
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::{
        fallback_answer, fallback_pieces, fallback_target, google_target, guess_source,
        merge_missing, refused, split_long, CHUNK, FALLBACK_QUERY_BYTES,
    };

    #[test]
    fn a_refusal_puts_the_primary_engine_to_sleep() {
        // Only a rejection of the caller as a whole is worth sitting out; a 400 or 429 can
        // be about this one request.
        assert!(refused(401));
        assert!(refused(403));
        assert!(!refused(400));
        assert!(!refused(429));
        assert!(!refused(500));
    }

    #[test]
    fn the_secondary_engine_only_fills_the_slots_the_primary_left_empty() {
        let mut slots = vec![
            "one".to_string(),
            String::new(),
            "three".to_string(),
            String::new(),
        ];
        let filled = merge_missing(&mut slots, &[1, 3], vec!["zwei".to_string(), String::new()]);
        assert_eq!(filled, 1);
        assert_eq!(slots, vec!["one", "zwei", "three", ""]);
    }

    #[test]
    fn the_secondary_engine_gets_a_source_language_for_han_text_too() {
        assert_eq!(guess_source("hello there"), Some("en"));
        assert_eq!(guess_source("中文正文"), Some("zh-CN"));
        // A Japanese sentence with kanji must not be read as Chinese.
        assert_eq!(guess_source("今日は良い天気です"), Some("ja"));
        assert_eq!(guess_source("한국어 문장"), Some("ko"));
        assert_eq!(guess_source("Привет"), Some("ru"));
        assert_eq!(guess_source("مرحبا"), Some("ar"));
        assert_eq!(guess_source("12345 !?"), None);
    }

    #[test]
    fn a_service_message_is_not_mistaken_for_a_translation() {
        assert_eq!(fallback_answer("hello", "你好"), Some("你好"));
        assert_eq!(fallback_answer("hello", " hello "), None);
        assert_eq!(
            fallback_answer("hello", "PLEASE SELECT TWO DISTINCT LANGUAGES"),
            None
        );
        assert_eq!(fallback_answer("hello", "INVALID LANGUAGE PAIR"), None);
        assert_eq!(
            fallback_answer("hello", "QUERY LENGTH LIMIT EXCEEDED"),
            None
        );
        assert_eq!(
            fallback_answer(
                "hello",
                "MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS"
            ),
            None
        );
    }

    #[test]
    fn a_long_text_is_split_into_queries_the_secondary_engine_takes() {
        let english = "alpha beta gamma ".repeat(60);
        let english = english.trim();
        let pieces = fallback_pieces(english);
        assert!(pieces.len() > 1);
        for (piece, _) in &pieces {
            assert!(piece.len() <= FALLBACK_QUERY_BYTES);
            assert!(!piece.is_empty());
        }
        assert!(pieces.iter().skip(1).all(|(_, spaced)| *spaced));
        let rebuilt = pieces
            .iter()
            .map(|(piece, _)| *piece)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(rebuilt, english);

        // Chinese has no spaces to break on, so cuts land between characters and the
        // answers join back without inserting spaces.
        let chinese = "\u{4e2d}".repeat(400);
        let pieces = fallback_pieces(&chinese);
        assert!(pieces.len() >= 3);
        for (piece, _) in &pieces {
            assert!(piece.len() <= FALLBACK_QUERY_BYTES);
            assert!(piece.chars().all(|ch| ch == '\u{4e2d}'));
        }
        assert!(pieces.iter().skip(1).all(|(_, spaced)| !*spaced));
        let chars: usize = pieces.iter().map(|(piece, _)| piece.chars().count()).sum();
        assert_eq!(chars, 400);
    }

    #[test]
    fn a_long_paragraph_is_split_into_requests_the_primary_engine_takes() {
        let chinese = "\u{4e2d}".repeat(CHUNK * 2 + 20);
        let pieces = split_long(&chinese);
        assert_eq!(pieces.len(), 3);
        for (piece, _) in &pieces {
            assert!(piece.chars().count() <= CHUNK);
        }
        assert!(pieces.iter().skip(1).all(|(_, spaced)| !*spaced));
        let rebuilt: String = pieces.iter().map(|(piece, _)| *piece).collect();
        assert_eq!(rebuilt, chinese);

        let english = "alpha beta gamma ".repeat(150);
        let english = english.trim();
        let pieces = split_long(english);
        assert!(pieces.len() > 1);
        for (piece, _) in &pieces {
            assert!(piece.chars().count() <= CHUNK);
            assert!(!piece.is_empty());
        }
        assert!(pieces.iter().skip(1).all(|(_, spaced)| *spaced));
        let rebuilt = pieces
            .iter()
            .map(|(piece, _)| *piece)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(rebuilt, english);
    }

    #[test]
    fn the_secondary_engine_gets_a_regional_chinese_code() {
        assert_eq!(fallback_target("zh"), "zh-CN");
        assert_eq!(fallback_target("zh-Hans"), "zh-CN");
        assert_eq!(fallback_target("zh-Hant"), "zh-TW");
        assert_eq!(fallback_target("ja"), "ja");
    }

    #[test]
    fn the_backup_engine_gets_a_regional_chinese_code() {
        assert_eq!(google_target("zh"), "zh-CN");
        assert_eq!(google_target("zh-Hans"), "zh-CN");
        assert_eq!(google_target("zh-Hant"), "zh-TW");
        assert_eq!(google_target("ja"), "ja");
    }
}
