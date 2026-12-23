//! Favorites: tracks, stations, albums, playlists and skins from any
//! source, in one list. Each is kept with the source it came from (its id
//! is `source\u{1f}id`), so a favorite folder opens from that source.

use crate::catalog;
use crate::http::ApiError;
use crate::sources::{Item, Listing, media_url, not_found};
use crate::store;

const FILE: &str = "favorites.json";
const SEP: char = '\u{1f}';
/// Where Internet Radio kept favorites of its own, before there was one list.
const OLD_RADIO: &str = "radio.json";
/// One change at a time, so two quick ones don't lose the first.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn list() -> Vec<Item> {
    store::read_json::<Vec<Item>>(FILE).await.unwrap_or_default()
}

/// The same thing, also when one came from the library and one from the playlist.
fn same(a: &Item, b: &Item) -> bool {
    a.id == b.id || a.url.is_some() && a.url == b.url
}

/// Puts the items not there yet at the end; how many that were.
fn add(favs: &mut Vec<Item>, items: Vec<Item>) -> usize {
    let before = favs.len();
    for i in items {
        if !favs.iter().any(|f| same(f, &i)) {
            favs.push(i);
        }
    }
    favs.len() - before
}

/// Radio's old list, moved into this one (the old file stays as radio.json.old).
async fn take_old_radio() {
    let Some(old) = store::read_json::<Vec<Item>>(OLD_RADIO).await else { return };
    let mut favs = list().await;
    let stations = old.into_iter().map(|i| Item { url: Some(media_url("radio", &i)), live: true, id: format!("radio{SEP}{}", i.id), ..i }).collect();
    add(&mut favs, stations);
    if store::write_json(FILE, &favs, false).await.is_ok() {
        let old = store::data_dir().join(OLD_RADIO);
        let _ = tokio::fs::rename(&old, old.with_extension("json.old")).await;
    }
}

/// Internet Radio's Favorites: the stations of the one list.
pub async fn stations() -> Listing {
    let _one = LOCK.lock().await;
    take_old_radio().await;
    Listing::of(list().await.into_iter().filter(|i| i.live).collect())
        .with("fav:remove", "Remove")
        .hint("Select stations anywhere in Internet Radio and press Add to Favorites. You can also paste a stream address into Search.")
}

/// The list itself (`favorites`), or a favorite folder opened from its source.
pub async fn browse(node: &str) -> Result<Listing, ApiError> {
    if node == "favorites" {
        let _one = LOCK.lock().await;
        take_old_radio().await;
        return Ok(Listing::of(list().await)
            .with("fav:remove", "Remove")
            .hint("Right-click anything in the library and choose Add to Favorites."));
    }
    let (sid, id) = node.split_once(SEP).ok_or_else(|| not_found("That favorite"))?;
    let mut l = Box::pin(catalog::browse(sid, id)).await?;
    // What's inside opens from the same source.
    for i in &mut l.items {
        i.id = format!("{sid}{SEP}{}", i.id);
    }
    l.actions.clear();
    Ok(l)
}

/// `fav:add` the items, listed by `sid`, or `fav:remove` them.
pub async fn action(sid: &str, action: &str, items: Vec<Item>) -> Result<String, ApiError> {
    let _one = LOCK.lock().await;
    take_old_radio().await;
    let mut favs = list().await;
    let mut n = items.len();
    match action {
        "fav:add" => {
            let own = |i: Item| if i.id.contains(SEP) { i } else { Item { id: format!("{sid}{SEP}{}", i.id), ..i } };
            n = add(&mut favs, items.into_iter().map(own).collect());
            if n == 0 {
                return Ok("Already in Favorites".into());
            }
        }
        "fav:remove" => favs.retain(|f| !items.iter().any(|i| i.id == f.id)),
        _ => return Err(not_found("That action")),
    }
    store::write_json(FILE, &favs, false).await?;
    Ok(if action == "fav:add" { format!("Added {n} to Favorites") } else { format!("Removed {n}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thing_is_kept_once() {
        let song = |id: &str, url: Option<&str>| Item { url: url.map(str::to_owned), ..Item::track(id, "Song") };
        let mut favs = Vec::new();
        assert_eq!(add(&mut favs, vec![song("spotify\u{1f}1", Some("/media/spotify/1.wav"))]), 1);
        // The same song from the playlist.
        assert_eq!(add(&mut favs, vec![song("playlist\u{1f}/media/spotify/1.wav", Some("/media/spotify/1.wav"))]), 0);
        // Files have no address: two of them aren't the same.
        assert_eq!(add(&mut favs, vec![song("file\u{1f}/a.mp3", None), song("file\u{1f}/b.mp3", None), song("file\u{1f}/a.mp3", None)]), 2);
    }

    #[tokio::test]
    async fn radios_old_favorites_move_in() {
        store::init(std::env::temp_dir().join(format!("gamp-core-links-{}", std::process::id())), None);
        store::write_json(OLD_RADIO, &vec![Item::track("http://a.example/live", "Station A")], false).await.unwrap();
        action("local", "fav:add", vec![Item::track("1", "A song")]).await.unwrap();
        assert_eq!(list().await.len(), 2);
        assert!(!store::data_dir().join(OLD_RADIO).exists());
        // Radio's own Favorites shows the station only, ready to play.
        let l = stations().await;
        assert_eq!((l.items.len(), l.items[0].title.as_str()), (1, "Station A"));
        assert!(l.items[0].url.as_deref().unwrap().starts_with("/media/remote/radio/"));
        action("radio", "fav:remove", l.items).await.unwrap();
        assert_eq!(list().await.len(), 1);
    }
}
