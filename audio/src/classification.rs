//! Local, whole-name matches. No substring search in paths, titles or publisher IDs.
use crate::DEFAULT_GROUP;

fn rule(raw: &str) -> Option<&'static str> {
    let file = raw.trim();
    let stem = match file.rsplit_once('.') {
        Some((stem, ext)) if ext.eq_ignore_ascii_case("exe") => stem,
        _ => file,
    };
    let key: String = stem
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_' | '.'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    Some(match key.as_str() {
        "valorant"
        | "valorantwin64shipping"
        | "leagueoflegends"
        | "cs2"
        | "overwatch"
        | "dota2"
        | "pubg"
        | "tslgame"
        | "minecraft"
        | "fortniteclientwin64shipping"
        | "eldenring"
        | "lostark"
        | "maplestory"
        | "로스트아크"
        | "메이플스토리" => DEFAULT_GROUP,

        "discord"
        | "discordcanary"
        | "discordptb"
        | "discorddevelopment"
        | "디스코드"
        | "vesktop"
        | "legcord"
        | "kakaotalk"
        | "카카오톡"
        | "line"
        | "라인"
        | "telegram"
        | "telegramdesktop"
        | "텔레그램"
        | "slack"
        | "slacktechnologiesslack"
        | "teams"
        | "msteams"
        | "microsoftteams"
        | "microsoftteamsclassic"
        | "skype"
        | "lync"
        | "zoom"
        | "zoomworkplace"
        | "cpthost"
        | "webex"
        | "webexmta"
        | "ciscowebexmeetings"
        | "teamspeak"
        | "teamspeak3client"
        | "ts3clientwin64"
        | "ts3clientwin32"
        | "mumble"
        | "guilded"
        | "whatsapp"
        | "whatsappdesktop"
        | "5319275awhatsappdesktop"
        | "signal"
        | "wechat"
        | "weixin"
        | "messenger"
        | "facebookmessenger"
        | "googlemeet"
        | "naverworks"
        | "jandi" => "chat",

        "sonora"
        | "소노라"
        | "spotify"
        | "spotifyabspotifymusic"
        | "스포티파이"
        | "applemusic"
        | "appleincapplemusicwin"
        | "itunes"
        | "tidal"
        | "deezer"
        | "qobuz"
        | "amazonmusic"
        | "musicbee"
        | "foobar2000"
        | "aimp"
        | "winamp"
        | "youtubemusic"
        | "youtubemusicdesktopapp"
        | "ytmdesktop"
        | "pear"
        | "pearmusic"
        | "melon"
        | "melonplayer"
        | "멜론"
        | "지니뮤직"
        | "geniemusic"
        | "genieplayer"
        | "bugs"
        | "bugsplayer"
        | "벅스"
        | "vibe"
        | "navervibe"
        | "flo"
        | "플로"
        | "vlc"
        | "vlcmediaplayer"
        | "potplayer"
        | "potplayer64"
        | "potplayermini"
        | "potplayermini64"
        | "팟플레이어"
        | "곰플레이어"
        | "gom"
        | "gomplayer"
        | "gom64"
        | "gomplayerplus"
        | "kmplayer"
        | "kmplayer64"
        | "mpv"
        | "mpvnet"
        | "mpchc"
        | "mpchc64"
        | "mpcbe"
        | "mpcbe64"
        | "wmplayer"
        | "mediaplayer"
        | "windowsmediaplayer"
        | "microsoftzunemusic"
        | "microsoftzunevideo"
        | "musicui"
        | "videoui"
        | "groovemusic"
        | "미디어플레이어"
        | "영화및tv"
        | "netflix"
        | "4df9e0f8netflix"
        | "disney+"
        | "disneyplus"
        | "youtube"
        | "twitch"
        | "plex"
        | "plexamp"
        | "kodi"
        | "jellyfinmediaplayer"
        | "chrome"
        | "googlechrome"
        | "chromium"
        | "msedge"
        | "microsoftedge"
        | "firefox"
        | "mozillafirefox"
        | "whale"
        | "naverwhale"
        | "네이버웨일"
        | "brave"
        | "bravebrowser"
        | "vivaldi"
        | "opera"
        | "operagx"
        | "zenbrowser" => "media",
        _ => return None,
    })
}

pub fn classify(name: &str, exe: &str) -> &'static str {
    classify_app(name, exe, "")
}

pub(super) fn classify_app(name: &str, exe: &str, app: &str) -> &'static str {
    let package = app
        .strip_prefix("aumid:")
        .and_then(|id| id.split_once('!'))
        .and_then(|(family, _)| family.rsplit_once('_'))
        .and_then(|(package, _)| rule(package));
    let file = exe
        .trim()
        .trim_matches('"')
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let executable = rule(file);
    let title = if name.eq_ignore_ascii_case(exe) {
        None
    } else {
        rule(name)
    };
    let mut known = [executable, title, package].into_iter().flatten();
    let first = known.next().unwrap_or(DEFAULT_GROUP);
    if known.all(|g| g == first) {
        first
    } else {
        DEFAULT_GROUP
    }
}
