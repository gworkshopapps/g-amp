# Changelog

What changed in each Gamp release. Downloads are on the Releases page.

## 0.3.62 (not released yet)

- Mac: on some network drives, saving a playlist or changing a song's tags in File Info always failed ("Operation not supported"). Both work there now. The songs themselves were never harmed.
- When Gamp can't save its settings (a full disk, for example), it says so again every minute, keeps trying, and asks before it closes.
- Problem reports say what couldn't be saved and the kind of error, never a file's name or folder.

## 0.3.61 (2026-12-31)

A big check of all of Gamp's code. The most important of what it fixed:

- Synology: songs in the playlist play again after the computer slept or the NAS restarted. After a sleep, the first song from Navidrome, Jellyfin, WebDAV and similar servers is no longer skipped.
- One damaged spot in an AAC or Apple Lossless song no longer ends the song, and AAC radio stations keep playing.
- Plex and Jellyfin: Gamp makes sure it's your own server before it signs in, also when a server sends it on to another address. A server you removed stays removed. One NAS that doesn't answer no longer holds up the others.
- Files on a slow or sleeping drive no longer freeze Gamp's windows: covers, File Info, Favorites, skins and presets.
- Titles in Russian, Greek, Japanese, Korean, Czech and other scripts show in the main window.
- Playlist: with several songs selected, a click on one selects just that one, so Delete no longer takes them all. A radio station after a song starts. Songs added while shuffling don't bring back the ones already played.
- Playlist: a click on REM removes the selected songs. Undo no longer takes away songs added since, and Play after Clear no longer starts the old song.
- Albums and songs whose names begin with dots ("...And Justice for All") are in the library. The library list stays where it is, with your search, when a scan ends or a favorite is removed.
- Radio stations with an address like .../live.mp3 show their song titles and are connected again after a break.
- Podcasts and books that come up by themselves go on where you left them. The first chapter of a book can be picked again, and a new speed counts for the next chapter, too.
- Shuffle: taking a song off the list no longer brings back the ones already played.
- Local Media: albums on two discs are in order (Gamp reads your library once more for that), and a song that couldn't be read once gets its name at the next scan.
- File Info: songs from Local Media can be edited. Changing the artist of an Ogg or Opus song keeps its other artists. The comment of songs from iTunes is the real one.
- The minimize button works on a Mac (it did nothing). It takes only the open windows, and they come back together. Menus at the right edge of the screen no longer cover each other.
- Sound: no crackle from the volume slider and no click from Pause. "Stop after this track" plays the song to its end with a crossfade, too. 5.1 and 7.1 files: the speakers at the back are heard.
- Recordings and downloads without a length in them, and WAV files from a recorder that lost its power, play and can be moved in.
- G-Drop: the picture isn't stretched in full screen, and its button for that can be seen on every screen.
- Changing the size, or moving to a screen with another scale, keeps Gamp's windows where they belong. Slow scrolling with a trackpad works in every list.
- Scrobbling: a song on repeat counts each time, with the right time.
- Two people signed in on one computer can both use Gamp, and another program on Gamp's port no longer stops radio and streaming.
- Windows: Gamp's questions come up in front. An update is only installed when it carries our signature.
- Linux: questions show on older systems, too, and connecting to a share no longer holds up everything else.
- `gamp --selftest` leaves your playlist and settings alone.

## 0.3.60 (2026-12-30)

- On Windows, Gamp could stop reacting at its very first start: it waited for an answer to a question nobody could see. Now the question shows, and Gamp keeps working while it's open.
- On Windows, the buttons in Gamp's questions say what they do, like "Got it" and "Turn off", instead of OK and Cancel.

## 0.3.59 (2026-12-30)

- Synology: a short name (like nas) is looked up only on your own network. Gamp asks before it uses it as a QuickConnect ID. A QuickConnect ID is typed as mynas.quickconnect.to.
- File Info changes only the entries you edit. A save could take away a song's second artist, second genre or second cover. Every save is checked before it replaces the song; if something isn't right, the song stays as it was. A year typed over a date in Japanese letters no longer closes Gamp.
- A title of thousands of letters no longer freezes the window.
- Crossfade: when the next song couldn't be opened, Play, Pause and Stop could stop answering.
- Linux: an update can no longer write over another program's AppImage that Gamp was started from.
- Settings recommends https:// for server addresses.

## 0.3.58 (2026-12-28)

- Menus, the Media Library and Settings work by keyboard alone. Alt+F (⌥F on a Mac) opens the main menu, Shift+F10 what a right-click opens; arrows, Enter, Esc and letters do the rest. In the library, Tab goes through the list on the left, the search box, the headers, the songs and the buttons. Ctrl+Tab goes to the next window. Page Up, Page Down, Home and End work in the library and the playlist, and Shift with the arrows selects several songs in the library.
- Settings › Keyboard shortcuts: Clear did nothing. It takes the key away now.
- SoundCloud blocks apps like Gamp at times (it did in December 2026): links, search and saved SoundCloud songs then don't work. Gamp now says so, instead of asking for an update that wouldn't help. They work again by themselves when SoundCloud stops.

## 0.3.57 (2026-12-28)

- Mac: Gamp's icon is as big as the other apps' in the Dock (it was a little bigger).

## 0.3.56 (2026-12-26)

- Crossfade on Next and Previous too, if you like (Options › Crossfade › Also on Next and Previous): the song you hear plays on until the next one is ready, then one fades into the other. Not for radio, podcasts and audiobooks.
- Linux: fixed crackles. They could be heard with PipeWire, and on computers without PulseAudio or PipeWire (ALSA's own mixer, or the sound card used directly); with PulseAudio we found none. Gamp had as little as 20 milliseconds of sound ready, at times next to nothing; now it is about 100.
- Linux: `gamp status` tells every time the sound stopped short. It used to say 0, whatever happened.
- `gamp status` right after a change of songs no longer tells the last song's position.

## 0.3.55 (2026-12-26)

- Only the window you're in has a lit title bar: one could stay lit after you clicked somewhere else.
- Equalizer: every slider's groove runs through the middle of its handle, the names are centred under them, and fine lines mark +12, 0 and -12 dB. In GAMP Modern and GAMP Classic.
- GAMP Classic: the library's buttons and column headers, and the menus, have the windows' colours now instead of light grey.
- The next button no longer shows a sliver of the one beside it, in every skin.
- First start: Gamp picks a size that suits the screen (it was tiny on a 4K one), the next one up if Windows is set to larger text, and a place where the library fits beside the player. Yours stays as you set it.
- Nothing is cut off in small windows any more, in any language: buttons, checkboxes and long lines go on in the next line.

## 0.3.54 (2026-12-26)

- A song a server converts while it plays is waited for again when the server pauses for 15 seconds or more (0.3.53 ended it).
- Problem reports say "network" or "not found" when a server or station doesn't answer, not just "other".
- Scrobbling: a play the service refuses no longer takes the other waiting plays with it.

## 0.3.53 (2026-12-25)

- Undo: many single songs played one after the other no longer push your own playlist out of reach.
- Synology: a password that was changed on the NAS is tried once, not for every song, so the NAS doesn't lock you out.
- Japanese, Chinese and Korean can be typed in every field, with the system's own input method.
- A radio station or song whose connection stands still is connected again after 15 seconds, not a minute.
- Settings: "Connecting…" goes once a server is connected.

## 0.3.52 (2026-12-25)

- **GAMP Modern**, a new look for the same windows (right-click › Skins). GAMP Classic stays, and the light line down its windows no longer breaks off at the title bars.
- G-Drop: eight new visuals (Acid Tunnel, Third Eye, Liquid Acid, Fractal Bloom, Cymatics, Thousand Eyes, Electric Storm, Stardust Vortex) in place of the simple shapes, and new Fireworks, Digital Rain and Neon Rain. Bass, mids and treble each move something of their own.
- Sign-ins to servers, Spotify and ListenBrainz are encrypted on your computer, with the key in the Mac's keychain, Windows' Credential Manager or the Linux keyring. The ones you have are taken over by themselves.
- **Undo for the playlist:** Ctrl+Z (⌘Z on a Mac) brings back what was removed, cleared, sorted or replaced, up to ten steps. REM › CROP with nothing selected no longer empties the list.
- Settings: Remove on a server asks once more, a failed sign-in keeps what you typed, errors are said under the button you pressed, and a music folder that isn't there is refused.
- An empty library has an Add folder… button.
- G-Drop: two visuals that took twenty times as long to draw as the rest are as quick now.
- `gamp --selftest` also does what people do most: folders, servers, playlists, skins, closing and opening again.

## 0.3.51 (2026-12-25)

- Opening a big folder, or files on a slow drive, no longer freezes the window: Gamp reads them in the background and says LOADING FILES.
- A server address typed without `https://` uses https wherever the server has it, and a certificate that isn't trusted is said so.
- A radio station that drops for a moment is connected again by itself.
- CUE sheets can be picked in the Open files dialog.

## 0.3.50 (2026-12-25)

- **Mac:** the sound has twice the time in reserve, so a busy moment of the computer is less likely to be heard.
- `gamp status --json` also tells when the system asked for sound late (`late`, `late_latest`) and how many damaged pieces were passed over (`damaged`).
- A stream that hangs holds nothing else up: Pause, Stop, Next and another song answer at once.
- A short break in the internet connection doesn't end a song: Gamp keeps trying while there is music in hand, and for a minute after.
- Your playlist, settings, sign-ins and favorites are safer: a full drive or a crash while saving leaves the last good copy, and a damaged file is kept beside the new one instead of being written over.
- A SoundCloud link that can't be opened no longer makes the next list replace your playlist.
- An update you started, and the media keys on Windows and Linux, work while Gamp is stopped and left alone.
- Closing Gamp doesn't wait for a library scan.
- Spotify: a song that is cut off goes on from there, and one that can't be played is skipped, instead of silence to its end.
- SoundCloud: hours into a long mix, the sound stays at its place when SoundCloud's links are renewed.
- Radio: the song a station names shows in the display, and an old SHOUTcast station that goes quiet is given up.
- Several files opened together from Windows Explorer go into one playlist, in one Gamp.
- Linux: file names in an old encoding are played and saved; a failed AppImage update leaves the old Gamp in place.
- Media Library: big lists sort at once, and the song you picked stays picked.
- Google Drive's drive is found on Windows.
- `gamp play` leaves music that is playing alone, and a link's full address is never shown to the command line or an assistant.
- "Stop after current track" also works inside a CUE album or a book with chapters. The I in the main window opens File info. The equalizer's AUTO says it isn't available.
- Security fixes in Gamp's local server.

## 0.3.49 (2026-12-24)

- **Linux:** Alt+L opens the Media Library only. Before, a file dialog came with it when the key was held a moment.
- **Linux:** Gamp goes on while a file dialog is open: the song, the display and the command line.
- **Linux:** when no program on the computer installs .deb files, Update Gamp says so and opens the download page. Before, it claimed to have opened an installer.
- **Windows:** the downloaded installer is removed after an update.

## 0.3.48 (2026-12-24)

- **Streams don't tremble on a slow connection.** When the sound ran out, Gamp played each bit as it trickled in, dozens of tiny gaps in a row. Now it waits until two seconds are ready, then goes on from the same place.
- **Windows:** the installer, started by hand while Gamp is open, lets Gamp save and close first. Before, changes from the last ten seconds were lost.
- **Windows:** the music comes back every time the sound service restarts, not just the first time.
- What you change is saved a second later, not up to ten.

## 0.3.47 (2026-12-24)

- **Updates download fast every time.** GitHub sometimes sends a file at a crawl, so an update could take ten minutes. Gamp now notices, connects again and goes on from the same place. The progress stays in the display, and clicking Update Gamp again doesn't start it over.
- An update is installed only if it is exactly the file the release lists.
- **Windows:** a click counts even if the pointer was already resting there when Gamp opened, and no black window flashes up during an update.
- Synology: your password is sent inside the request, no longer in its address, where a server's log could keep it.
- Podcasts whose feed is in an older text format show accents and other letters right.
- A podcast feed that never ends is given up instead of filling the memory.

## 0.3.46 (2026-12-23)

- **Windows:** Gamp and its installer are signed by Fill in the Blank, LLC. Windows may still warn for a while, until enough people have installed it.
- **Next and Previous** pass over songs whose file is gone; before, the old song just played on.
- A playlist on repeat where nothing can play (the network is down, say) is tried once, not round and round.
- After Wi-Fi drops or the computer sleeps, a stream that went quiet is asked for again from the same place; a station that stays quiet no longer hangs.
- **No speakers or headphones yet when Gamp starts:** it says NO SOUND DEVICE and plays as soon as there is one. Before, it stayed silent until you restarted it.
- Opening several playlists at once, or files together with a web address, brings all of them.
- Read extended info no longer turns the tracks of a CUE album or the chapters of a book into the whole file.
- Opening a file while Gamp is busy with a big folder no longer starts a second Gamp.
- Playlists in WPL, ASX and XSPF whose names have letters written as codes (`&#39;`) are read right, and a title on two lines no longer spoils a saved playlist.
- `gamp status --json` tells how often the sound stopped short (`dropouts`), to help find the cause of crackling.
- Favorites, sign-ins and other lists are safer when the computer loses power, and sign-in files are never readable by other users, not even while they are saved.

## 0.3.45 (2026-12-23)

- **G-Drop has a search bar:** click it (or press /) and type part of a name. The list opens beside the picture; up and down try presets as you go, Enter keeps one. It isn't there in full screen, and the long Presets menu is gone.
- **24 new visualizers**, 72 in all: spirals, helixes, roses, turning polygons, fountains and rain.

## 0.3.44 (2026-12-23)

- **Favorite what's playing:** press F, or right-click the player and choose "Add what's playing to Favorites". It works for anything: a file, a stream, a station, a podcast, a song from any source.
- Favorites is one list now. Stations saved in Internet Radio's own Favorites move into it, and Internet Radio › Favorites shows its stations.
- A favorited track of a CUE album, or a chapter, plays just that part instead of the whole file.
- The same song isn't listed twice when you add it from the library and from the playlist.
- G-Drop: a visualizer you pick from the Presets list stays, also after a restart. Before, Cycle presets stayed on and soon changed it. To cycle again, press R in G-Drop.

## 0.3.43 (2026-12-22)

- **Your server sign-ins stay.** In 0.3.36 to 0.3.42, turning on Discord or signing in to Last.fm or ListenBrainz could erase the sign-ins for your music servers (Plex, Synology and others), and adding a server could erase the Discord, Last.fm and ListenBrainz ones. They no longer touch each other. Sign-ins that were already erased can't be brought back: please enter those again.
- Mac: Gamp checks that an update is signed by its maker before it installs it.
- Windows: updating works when your user folder has an apostrophe in its name.
- Only an urgent update opens a box by itself. For any other, the "Update Gamp" button in the title bar is there until you update.
- Picking a damaged song no longer plays the wrong song next.
- Damaged songs, playlists and skins no longer crash Gamp or make it hang.
- Security fixes.

## 0.3.42 (2026-12-21)

- Linux: on a Wayland desktop such as GNOME or KDE, Gamp opens only the windows you left open, docked together, instead of all of them in a pile. It runs through XWayland where there is one; `GAMP_WAYLAND=1` keeps it on Wayland itself.

## 0.3.41 (2026-12-21)

- Linux: on a Wayland desktop, moving over a menu with sub-menus no longer crashes Gamp.
- MP3 files with a faulty ID3 tag play instead of being called damaged, and seeking works in MP3s with stray data between the music.
- When a song can't play, Gamp says why in plain words: the disk or network drive can't be read, the file is empty, or there is no audio in it that Gamp can read.

## 0.3.40 (2026-12-21)

- When the sound device goes away (a headset unplugged, another device chosen), the music carries on from the same place on the device the computer uses next, or when one is plugged in again. Before, on Windows and Linux, Gamp could stay silent until it was restarted.

## 0.3.39 (2026-12-19)

Sharp at every size, and a lot of playback fixes.

- **Sharp at every size:** at 110% to 300%, and on high-resolution screens, text in the playlist, library and menus is drawn at the size it shows instead of being stretched (thanks to SamonHimself).
- **One Gamp at a time:** opening a song while Gamp is open plays it there, instead of starting a second Gamp that could replace your saved playlist (Windows and Linux).
- Removing or moving songs while one plays no longer stops the music after it or shows the wrong title.
- A missing or damaged file is skipped instead of ending the playlist, and songs on a drive that isn't connected stay in the playlist.
- Shuffle plays every song once before it stops.
- Gapless albums have no gap when the sound card runs at another sample rate.
- Play works again after a pause in a track's last seconds; a crossfade into a very short track no longer stops playback; a damaged file can't silence the songs after it.
- Skins with their own number font show it in the time display.
- A folder added in Settings is always scanned, and a network share that isn't connected keeps its songs in the library.
- Growing Gamp can't push its windows off the screen.
- **Security:** other websites can't reach Gamp's local server, error messages never include a server's address or sign-in, and looking for your Plex server never sends your sign-in to an address that hasn't been checked.
- Linux: missing media keys are no longer reported as a crash.

## 0.3.38 (2026-12-17)

Control Gamp from a terminal or an AI assistant, and an update you can't miss.

- **Command line:** with Gamp open, `gamp status`, `play`, `pause`, `next`, `volume 40`, `seek 1:30`, `open` a file, folder or radio address, `queue`, `skins`, `skin NAME` and more; `--json` for scripts, `gamp --help` for the list.
- **AI assistants (MCP):** `gamp mcp` lets an AI assistant play, pause, change tracks, volume and skins and read what's playing. Off until you turn on Options › Let AI assistants control Gamp.
- **Updates are easy to see:** when a newer Gamp is out, an orange "Update Gamp" button sits in the main window's title bar until you update (one click installs it), alongside the question Gamp already asks when it starts.
- Linux: windows follow the pointer when dragged, and resizing no longer flickers black (thanks to SamonHimself).
- FLAC and MP3 files with an unusual ID3 tag in front now play instead of failing.
- Crash and playback-problem reports say more about the cause (Linux crashes name the library; Windows errors give their real reason).

## 0.3.37 (2026-12-11)

Keyboard shortcuts you can change, and a tidier Windows installer.

- **Keyboard shortcuts you can change:** Options › Keyboard shortcuts… (or Media Library › Settings) lists every command with its key. Click Change and press the new keys; a key another command has is offered with "Use it here instead". Reset one or all to the defaults. Menus show your keys, the Mac way (⌥⇧⌘) on a Mac.
- Option (Alt) shortcuts such as Alt+E and Alt+G now work on a Mac.
- **Windows installer:** new installs go to your user's Programs folder (no administrator prompt; an existing copy stays where it is), installing over an older Gamp just updates it, and uninstalling also lets go of the file types Gamp opened.
- Each release lists its files' checksums in SHA256SUMS.txt.

## 0.3.36 (2026-12-10)

Audiobooks, podcasts and the classic extras.

- Gamp speaks Vietnamese (Tiếng Việt), in the app and the web player.

- **Audiobooks:** Local Media has an Audiobooks section (.m4b files, a folder named Audiobooks, or books tagged Audiobook), apart from your music. A book opens as its chapters (M4B, M4A and MP3 chapters), one per playlist row.
- **Picks up where you left off:** audiobooks, podcast episodes and anything over 20 minutes go on from where you stopped. Episodes heard to the end are dimmed in the Media Library, and ones you're part way through show the time still to go.
- **Speed for podcasts and audiobooks** (Playback › Speed, 0.75× to 3×), with voices at their normal pitch. Music always plays at normal speed. Shift+Left and Shift+Right jump 30 seconds.
- **Crossfade** (Options › Crossfade, 2 to 10 seconds). Never between chapters or episodes.
- **ReplayGain settings** (Options › ReplayGain): off, track or album, and a level from −6 to +6 dB.
- **CUE sheets:** an album ripped to one file with a .cue plays as its tracks. Opening the folder shows the tracks, not the big file.
- **Album art in Now Playing** (Control Center, AirPods, the Windows media overlay), from the file or a cover.jpg beside it.
- **Scrobbling to ListenBrainz** (Media Library › Settings › Scrobbling: paste your user token). Music only, never radio, podcasts or audiobooks.

## 0.3.35 (2026-12-10)

One Mac download.

- **One Mac download for every Mac:** Gamp-0.3.35-macOS.dmg runs on Apple silicon and Intel Macs, with a new install window: drag Gamp onto Applications.

## 0.3.34 (2026-12-07)

More music plays.

- **Opus and WavPack:** `.opus` files (and Opus in `.ogg`, `.webm` and `.mka`) and `.wv` files now play, seek and show their length.
- **Apple Lossless in CAF** files plays too.
- **Seeking near the end of M4A and AAC files** works after the whole song has loaded.
- **Problem reports name the file type** when a track can't play (for example "unsupported format: wma"), from a fixed list of format names, so the type, never the file's name, is what's sent.

## 0.3.33 (2026-12-05)

Streaming keeps playing when your computer is busy.

- **No more skips under load:** Gamp keeps five seconds of music ready (it was half a second), so a busy disk or a computer short on memory no longer makes SoundCloud and other streams stutter. The equalizer, volume and pause still answer at once.
- **Seek and stop after this track near a song's end** act on the song you are hearing, even when the next one is already loading.
- **Problem reports say why a track couldn't play** (not found, no access, unsupported format, damaged file, network), still in Gamp's own words and never your file names or titles.

## 0.3.32 (2026-12-02)

Old playlists open, and G-Drop has cleaner looks.

- **Old playlists open:** lists saved by older Windows players (their text and their `C:\Music\…` paths) no longer come up empty. When a list names a disk or folder that is not here, Gamp looks for the same folders beside the playlist and up to two folders above it.
- **More playlist types:** WPL, ASX, XSPF and B4S open too, next to M3U and PLS.
- **Eight new G-Drop presets (48 in all):** rings and bars on black with colour gradients: Pulse Ring, Neon Halo, Glass Ring, Sunset Ring, Mirror Bars, Midnight Bars, Skyline and Afterglow.

## 0.3.31 (2026-12-02)

Usage and problem reports, the same way as the other GWorkshop apps, and nothing that identifies you.

- **Usage and problem reports:** Gamp sends a count each time it starts (version, system, language) and a short report when something goes wrong. A report holds only one of Gamp's own fixed messages, or the place in Gamp's code where it crashed. Never your music, file names, song titles, accounts or addresses. No account, no number for your copy of Gamp, no IP address.
- **Your choice:** Gamp tells you on first start. Right-click › Options › Help improve Gamp: send usage and problem reports turns them off.
- **0.3.30's stats are erased:** the row 0.3.30 kept for your copy of Gamp is deleted when you update.
- **Delete my data…** erases everything Gamp keeps on your computer, then closes Gamp.
- **Dutch and Portuguese:** the delete dialog uses one word throughout.

## 0.3.30 (2026-11-22)

- **Anonymous usage stats, your choice.** To see what to improve, Gamp can send a few anonymous facts when it starts: its version, your system and language. It never sends your music, files, accounts or addresses, and no IP addresses are kept. Gamp asks on first start, and nothing is sent until you answer.
- **Opt out any time:** right-click › Options › Share anonymous usage stats. Turning it off also erases what was sent.
- **Delete my data:** Options › Delete my data… erases the stats and everything Gamp keeps on your computer (settings, sign-ins, playlists, skins), then closes Gamp.
- **Help…** in the right-click menu opens the user guide in your language.

## 0.3.29 (2026-11-18)

Smoother playback.

- **No more skips on online music:** SoundCloud, radio, Plex, NAS and other network tracks are read well ahead, so a slow moment on the network isn't heard. A dropped connection picks up again without a gap.
- **Song changes:** the next network track connects before the current one ends.
- **Easier on speakers:** loud peaks are turned down smoothly instead of being cut off flat, and rumble too low to hear (under 25 Hz) is filtered out.
- **Window titles:** the default skin spaces its title letters so they read clearly.

## 0.3.28 (2026-11-17)

Gamp in four more languages: Dutch, Polish, Turkish and Korean.

- **Languages:** Nederlands, Polski, Türkçe and 한국어 join the eight Gamp already spoke. Gamp follows your system's language; Options › Language changes it.
- **Main display:** in Korean it stays in English, as in Japanese and Chinese, because skin fonts only have A to Z.

## 0.3.27 (2026-11-16)

The space bar plays and pauses.

- **Space bar:** pauses and resumes the track, or starts playing when the player is stopped. In the G-Drop window it still means next preset.
- **Donate:** a new entry in the main menu for anyone who wants to support Gamp. "Hide this" takes it out of the main menu; it stays under Options.

## 0.3.26 (2026-11-11)

Menus on Windows appear at once.

- **Windows menus:** they open instantly, in place. Windows used to play its window-opening animation on them, so they flew in.
- **Linux package:** names the window libraries Gamp loads, so a bare system installs them along with it.

## 0.3.25 (2026-11-11)

Menus on Linux, and a package for ARM.

- **Linux menus:** right-click and the menu button open their menus. In 0.3.24 and earlier they closed the moment they opened, so skins, options and Add to Favorites were out of reach.
- **Linux on ARM:** a new .deb for ARM computers (Raspberry Pi and others), next to the one for Intel and AMD.
- **Play after Stop:** the display shows the track playing right away. It used to wait until the mouse moved.
- **Small screens:** the library and G-Drop open fully on screen instead of running off the right edge.
- **Under the hood:** every package is now installed and run through Gamp's self-check before it goes into a release, and the libraries Gamp builds on are up to date.

## 0.3.24 (2026-10-29)

Favorites from the playlist, and menus that stay on screen.

- **Favorites from the playlist:** right-click a song in the playlist and choose Add to Favorites (or Remove). Works on a selection too, and on files from your own folders.
- **Menus stay on screen:** a menu near the bottom or right edge moves up or left so all of it shows. A list too long for the screen, like G-Drop's presets, goes on in More.
- **The playlist follows the music:** it scrolls to the track that's playing, when Gamp opens and whenever the track changes.

## 0.3.23 (2026-10-29)

Favorites, Audius, and a library that remembers your searches.

- **Favorites:** right-click anything in the library (a track, station, album, playlist or skin, from any source) and choose Add to Favorites. They're all together under Favorites at the top.
- **Recent searches:** open a source's Search and your last searches are listed. Double-click one to run it again.
- **Double-click:** plays just the track you clicked (or the ones you selected), not everything below it. Play all still plays the whole list.
- **Audius:** free, full-length music from independent artists, under Internet. Trending, Underground Trending and search (tracks, playlists, artists). No account needed.

## 0.3.22 (2026-10-29)

Your computer can sleep again while Gamp is open.

- **Sleep:** Gamp no longer keeps a Mac or Windows PC awake while nothing is playing. The sound output now rests a few seconds after playback stops or pauses, and wakes again when you press play.

## 0.3.21 (2026-10-28)

A nicer Mac install window.

- **Install window:** opening the Mac download now shows Gamp's own background, with an arrow from Gamp to the Applications folder.

## 0.3.20 (2026-10-27)

A fix for G-Drop in full screen.

- **G-Drop full screen stays put:** on Macs with Spaces, full-screen G-Drop could jump back and forth between screens. It now stays on the screen you put it on.

## 0.3.19 (2026-10-27)

A small follow-up to the eight-language release.

- **Letters from any script:** text the built-in font can't draw is now asked for once and drawn with a font the system already has, wherever Gamp runs.
- **Translations** for a few more of the player display's messages.

## 0.3.18 (2026-10-27)

Gamp speaks your language.

- **Eight languages:** English, Deutsch, Español, Français, Italiano, Português (Brasil), 日本語 and 简体中文. Gamp follows your computer's language; right-click › **Options › Language** picks another, and the menu item always says "(Language)" so you can find your way back.
- **Japanese, Chinese and Korean titles:** songs, artists and albums in those scripts now show in the playlist and Media Library, drawn with a font your system already has.
- The player's little display keeps the skin's own A-to-Z letters: accents are left off there, and in Japanese and Chinese its short messages stay in English.

## 0.3.17 (2026-10-26)

The Media Library shows it's working, and the Mac app opens with a double-click.

- **Busy, visibly:** the Media Library's Loading, Searching, Connecting and Scanning count their dots while they work, like the main display's CONNECTING, so a slow source plainly isn't stuck.
- **Signed and notarized by Apple:** on a Mac, open the `.dmg`, drag Gamp into Applications, and it opens with a double-click.

## 0.3.16 (2026-10-26)

Your recent searches, kept, and a display that shows it's working while a stream connects.

- **Recent searches:** the Media Library keeps your last five searches for each source (SoundCloud, Spotify, Internet Radio, Podcasts, the Skin Museum) right under its **Search**, newest first. Click one to run it again. They're still there after you quit.
- **Connecting, visibly:** while a SoundCloud track or radio stream opens, the display's `CONNECTING` dots count up, so you can see it's on its way and not stuck.
- **Signed and notarized by Apple:** on a Mac, open the `.dmg`, drag Gamp into Applications, and it opens with a double-click. No more Open Anyway.

## 0.3.15 (2026-10-24)

A crash fix for Macs, and a File Info window that shows everything.

- **Fixed: Gamp could quit when you saved a playlist on a Mac,** especially with a second screen. Dialogs (open, save, presets, skins, adding a music folder, the update question) now open just after the click that asks for them, so a window changing screens meanwhile can't take Gamp down.
- **If Gamp ever does crash,** it keeps the error message, and the next time you open it, right-click › **Report a problem…** sends that message along with your report.
- **File Info shows everything:** long titles, comments and web addresses wrap instead of being cut off, the window grows to fit, and **Copy** (or ⌘C) copies all of it as text.

Gamp isn't signed by Apple yet, so macOS asks you to confirm it once:

1. Open the `.dmg` and drag **Gamp** into **Applications**.
2. Open Gamp. When macOS says it can't check it (or "Apple could not verify…"), click **Done**, not Move to Trash.
3. Open **System Settings › Privacy & Security**, scroll down to **Security**, and click **Open Anyway** next to "Gamp was blocked to protect your Mac".
4. Click **Open Anyway** again and enter your password (or use Touch ID).

After that Gamp opens normally, and updates don't ask again. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Gamp.app`

Still says "damaged"? That copy is an older download: move it to the Trash and download it again.

## 0.3.14 (2026-10-24)

Long mixes, done right: Gamp opens where you were, jumps anywhere in a SoundCloud mix in a second, and shows hours.

- **Gamp opens where you were, every time.** Quit, force quit, or even crash in the middle of a track, and the next launch shows it paused at that spot, time on the display, position bar in place. Press Play (or double-click it) and it carries on. Stop no longer forgets your place, and a stream that's slow to connect keeps it.
- **Far jumps in SoundCloud mixes take under a second**, not ten or more: Gamp opens the stream at the piece you're jumping to instead of reading through everything before it. Reopening a long mix is much faster too, and it no longer re-measures a mix's thousand pieces each time.
- **Hours in the time display.** Past an hour the digits read 1:23:45 (hours, minutes, seconds), in the main window, shade mode and the playlist. Dragging the position bar shows the time you're dragging to.
- **Play pauses when it's already playing** instead of starting the track over.
- **Report a problem…** in the right-click menu opens a report with the last error, your Gamp version and system already filled in; add what happened and send. There's a matching form on GitHub.
- **G-Drop** keeps the preset you chose: ⌘H (hide) and ⌘R no longer act as G-Drop's H (random preset) and R (cycle) keys.
- The time display and position bar no longer jump back to the old place while a far seek is on its way, and a jump that was in flight is forgotten when you change track.
- One-digit hours: a recording over ten hours shows its hour as 9 in the big display (the title shows the full time).

Gamp isn't signed by Apple yet, so macOS asks you to confirm it once:

1. Open the `.dmg` and drag **Gamp** into **Applications**.
2. Open Gamp. When macOS says it can't check it (or "Apple could not verify…"), click **Done**, not Move to Trash.
3. Open **System Settings › Privacy & Security**, scroll down to **Security**, and click **Open Anyway** next to "Gamp was blocked to protect your Mac".
4. Click **Open Anyway** again and enter your password (or use Touch ID).

After that Gamp opens normally, and updates don't ask again. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Gamp.app`

Still says "damaged"? That copy is an older download: move it to the Trash and download it again.

## 0.3.13 (2026-10-23)

Windows that stay together, and music that picks up where you left off.

- **Gamp opens where you were.** Quit in the middle of a track (a three-hour SoundCloud mix, say), or even press Stop first, and Gamp opens on that track, paused at that spot, with the time showing. Press Play and it goes on from there. Your playlist comes back too, and Gamp saves every few seconds, so even a crash or a force quit loses only a moment.
- **Play pauses when it's already playing**, instead of starting the track over.
- **See where you're scrubbing to.** Dragging the position bar shows the time you're dragging to in the big display, not only in the title. Past 99 minutes, the display reads hours and minutes, so long mixes show the right time.
- **Docked windows stay docked across monitors.** Moving the player between a Retina screen and a bigger external one, plugging a monitor in, or changing the resolution no longer blows the windows apart. If the system pushes them around, they go back around the main window.
- **No more equalizer hiding behind the player.** Dragging the player to the top of a Mac's screen used to let macOS push it down onto the equalizer. Windows now snap to just under the menu bar and stop there together.
- **The equalizer's shade button no longer looks stuck down** when the window isn't the active one.

Gamp isn't signed by Apple yet, so macOS asks you to confirm it once:

1. Open the `.dmg` and drag **Gamp** into **Applications**.
2. Open Gamp. When macOS says it can't check it (or "Apple could not verify…"), click **Done**, not Move to Trash.
3. Open **System Settings › Privacy & Security**, scroll down to **Security**, and click **Open Anyway** next to "Gamp was blocked to protect your Mac".
4. Click **Open Anyway** again and enter your password (or use Touch ID).

After that Gamp opens normally, and updates don't ask again. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Gamp.app`

Still says "damaged"? That copy is an older download: move it to the Trash and download it again.

## 0.3.12 (2026-10-22)

Gamp opens on a Mac again.

- **Fixed: "Gamp is damaged and can't be opened."** The Mac app in the downloads wasn't fully signed, so macOS refused it outright, with no way to open it. It's signed now: macOS asks you to confirm it once (below) and then opens it.
- Clearer install steps for Mac and Windows, here, in the README and on the website.

Gamp isn't signed by Apple yet, so macOS asks you to confirm it once:

1. Open the `.dmg` and drag **Gamp** into **Applications**.
2. Open Gamp. When macOS says it can't check it (or "Apple could not verify…"), click **Done**, not Move to Trash.
3. Open **System Settings › Privacy & Security**, scroll down to **Security**, and click **Open Anyway** next to "Gamp was blocked to protect your Mac".
4. Click **Open Anyway** again and enter your password (or use Touch ID).

After that Gamp opens normally, and updates don't ask again. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Gamp.app`

Still says "damaged"? That copy is an older download: move it to the Trash and download it again.

## 0.3.11 (2026-10-22)

![Gamp wearing Winamp5 Classified, with the Skin Museum in the Media Library](https://raw.githubusercontent.com/gworkshopapps/g-amp/main/assets/screenshot-classified.png)

![Gamp wearing Vaporwave](https://raw.githubusercontent.com/gworkshopapps/g-amp/main/assets/screenshot-skins.png)

- **Skin Museum.** Skins › Skin Museum… (Alt+S) opens about 100,000 classic Winamp skins from the [Winamp Skin Museum](https://skins.webamp.org) right in the Media Library: the most popular, or search by name. Double-click one (or Use skin) and Gamp puts it on.
- **Surprise me** puts on a random favourite from the museum's top 2,000.
- **Keep this skin** adds a museum skin you like to your Skins menu for good; the ones you just try don't pile up.
- **Original skin (GAMP Classic)** is always one click away, in the Skins menu and on the museum page. The Skins menu now ticks the skin you're wearing.

Skins belong to their artists; Gamp downloads them from the museum when you pick them. Ones the museum flags as not safe for work stay out.

Gamp isn't signed by Apple yet, so macOS asks you to confirm it once:

1. Open the `.dmg` and drag **Gamp** into **Applications**.
2. Open Gamp. When macOS says it can't check it (or "Apple could not verify…"), click **Done**, not Move to Trash.
3. Open **System Settings › Privacy & Security**, scroll down to **Security**, and click **Open Anyway** next to "Gamp was blocked to protect your Mac".
4. Click **Open Anyway** again and enter your password (or use Touch ID).

After that Gamp opens normally, and updates don't ask again. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/Gamp.app`

## 0.3.10 (2026-10-22)

- **Gather windows.** Right-click › Gather windows (Alt+W) brings every open window back together: the main window fully on screen, the equalizer and playlist stacked under it, the Media Library and G-Drop beside them. On a Mac, clicking Gamp in the Dock does it too when a window has ended up off-screen (an unplugged display, say).
- **Much less CPU.** G-Drop no longer animates while nothing is playing (it holds its last frame, as Winamp's visualizers did): open and idle went from about 35% CPU to almost nothing. The Media Library no longer redraws 30 times a second while music plays (25% → 4%). Windows fully covered or on another desktop stop drawing, G-Drop's picture takes about half the work, and the other windows stay at 30 frames a second while it runs.

Gamp 0.3.9 offers this update by itself; older versions install it by hand.

## 0.3.9 (2026-10-21)

- **Gamp asks when a new version is out.** A dialog shows what's new, with **Update now** and **Later**. Update now downloads it, closes Gamp, swaps in the new version and opens it again. Later keeps "Update to Gamp …" in the right-click menu.
- **`gamp --update`** updates from a terminal.

If you have 0.3.8 or older, install this one by hand once (or right-click › Update to Gamp 0.3.9…). From here on, Gamp asks.

## 0.3.8 (2026-10-21)

- **See when tracks were posted, and how popular they are.** SoundCloud lists now have Posted, Plays and Likes columns. Click any header to sort; dates and counts start with the newest or biggest, and a second click reverses.
- **Latest from an artist.** Right-click a SoundCloud track and choose **Latest from …** to list all of that artist's uploads, newest first. Pasting an artist's link into Search does the same. Tracks SoundCloud only plays on its own site show dimmed.

- **Gamp opens the way you left it.** Windows you'd closed (G-Drop, the Media Library…) stay closed instead of popping up at launch. Reopen any of them from the main menu (right-click the player) or with Alt+E / G / K / L.

## 0.3.7 (2026-10-20)

- **Songs keep playing through a dropped connection.** If the Wi-Fi blips or a stream's link expires mid-song, Gamp reconnects and carries on from the same spot instead of ending the song. This covers every network source.
- **SEEKING... on the player** when a jump takes a moment (far into a long SoundCloud mix).
- **SoundCloud previews are labelled.** Tracks SoundCloud only lets you hear for 30 seconds show as "(preview)" in the playlist, with their real 0:30 length.

## 0.3.6 (2026-10-20)

- **Long tracks start in seconds.** SoundCloud's AAC streams (most tracks now, and every long mix) used to take up to a minute to begin; a 2-hour mix now starts in about 3 seconds.
- **CONNECTING... on the player** while a SoundCloud or other network track loads.
- **Search leaves out tracks SoundCloud only plays on its own site** (copy-protected label releases), so what you find plays.
- **When a track can't play, the player says why** instead of silently skipping.

## 0.3.5 (2026-10-19)

Right-click › Options › Sleep timer: the music stops after 15, 30, 45, 60 or 90 minutes, fading out over the last 30 seconds. The menu shows the minutes left; Off cancels it.

- **Ctrl+V** (⌘V on a Mac), or Options › Stop after current track: the song playing finishes, then Gamp stops.
- **Shift+V** fades out over 3 seconds and stops.

At sizes like 110%, 130% or 150% (⌘+ / Ctrl+), pixels and letters are now even: before, some columns were drawn twice and letter strokes came out uneven. 100%, 200% and 300% stay perfectly sharp.

- **Mac (Apple silicon, M1 and later):** `Gamp-v0.3.5-macOS-apple-silicon.dmg`
- **Mac (Intel):** `Gamp-v0.3.5-macOS-intel.dmg`
- **Windows:** `Gamp-v0.3.5-Windows-setup.exe`
- **Linux:** `Gamp-v0.3.5-Linux-amd64.deb` or `Gamp-v0.3.5-Linux-x86_64.AppImage`

## 0.3.4 (2026-10-19)

Make every window bigger or smaller like zooming a web page: **⌘+**, **⌘−** and **⌘0** on a Mac, **Ctrl+**, **Ctrl−** and **Ctrl+0** on Windows and Linux. Each press is 10%, from 100% up to 300%. Right-click › Options › Size lists the sizes too. The player, equalizer, playlist, Media Library, G-Drop and menus all grow together, stay docked, and Gamp remembers the size.

- Gamp keeps your playlist when it quits, however you quit it (⌘Q, the Dock, shutting down). Before, the last changes could be lost.
- **LIST › Save list** saves the playlist by name. **LIST › Load list** shows your saved playlists, or opens any `.m3u8`, `.m3u` or `.pls` file. Spotify, SoundCloud, radio and NAS songs all come back.
- In the Media Library, right-click a song (or press Shift+Enter) to **Add to playlist** without stopping what's playing.

- Clicking the picture no longer switches visuals; drag it to move the window.
- Resize from any edge or corner.
- A full-screen button next to close. Esc or a double-click leaves full screen.
- Right-click for every preset, next, previous and random, and **Cycle presets**: on, it changes by itself; off, it stays on the one you picked. Gamp remembers your choice.

Every window's title bar is now the same height as the player's.

- **Mac (Apple silicon, M1 and later):** `Gamp-v0.3.4-macOS-apple-silicon.dmg`
- **Mac (Intel):** `Gamp-v0.3.4-macOS-intel.dmg`
- **Windows:** `Gamp-v0.3.4-Windows-setup.exe`
- **Linux:** `Gamp-v0.3.4-Linux-amd64.deb` or `Gamp-v0.3.4-Linux-x86_64.AppImage`

## 0.3.3 (2026-10-19)

Loud and quiet songs now play at about the same volume. Files with ReplayGain tags (MP3, FLAC, M4A, Ogg and more, from any source: folders, NAS, Plex and the rest) are leveled by them, never pushed past their peak. Spotify uses its own leveling, like the Spotify app's "Normal" setting.

- **Save…** keeps your own presets; they show under Load.
- **From file…** opens Winamp `.eqf` presets and `.q1` preset libraries. You can also drop one on Gamp or double-click it in the Finder.
- The built-in presets now match Winamp's own. Before, several were off (Full Bass cut its lowest band) and all were about 1.6 times too strong.

If their desktop app is on your computer, Gamp finds the folder by itself and lists it under Network & Cloud. Online-only songs download when you play them.

- **Mac:** songs, playlists, skins and presets open from the Finder (double-click, Open With › Gamp). Before, nothing happened.
- AIFF files show up in folder listings.

- **Mac (Apple silicon, M1 and later):** `Gamp-v0.3.3-macOS-apple-silicon.dmg`
- **Mac (Intel):** `Gamp-v0.3.3-macOS-intel.dmg`
- **Windows:** `Gamp-v0.3.3-Windows-setup.exe`
- **Linux:** `Gamp-v0.3.3-Linux-amd64.deb` or `Gamp-v0.3.3-Linux-x86_64.AppImage`

## 0.3.2 (2026-10-19)

Liked Songs, playlists and search now show every song. Big libraries were cut short before (one test library of 8,035 liked songs showed only 316), because Spotify turned away the song-by-song lookups. Gamp now asks for songs in batches, the way Spotify's own apps do, and remembers them, so reopening a list is instant. If Spotify still holds songs back, Gamp says so instead of showing a list with gaps.

- **Windows:** opening, closing or rolling up the equalizer or playlist only moves windows docked to it, never a window parked elsewhere.
- **Synology:** QuickConnect addresses copied from the browser (like `mynas.de3.quickconnect.to`) work. A wrong password is reported straight away, and Gamp finds the NAS faster after you move between home and away.
- **SoundCloud:** your Likes and Playlists open without looking up your profile every time.
- **Display:** messages start scrolling from their first letter, and the song title picks up where it left off.
- **Updates:** turning off update checks also turns off the 6-hourly check.
- Leftover sign-in tokens from older versions are cleaned up.

- **Mac (Apple silicon, M1 and later):** `Gamp-v0.3.2-macOS-apple-silicon.dmg`
- **Mac (Intel):** `Gamp-v0.3.2-macOS-intel.dmg`
- **Windows:** `Gamp-v0.3.2-Windows-setup.exe`
- **Linux:** `Gamp-v0.3.2-Linux-amd64.deb` or `Gamp-v0.3.2-Linux-x86_64.AppImage`

## 0.3.1 (2026-10-18)

G-Drop now has **40 presets** (15 new): Kaleidoscope, Classic Analyzer, Sunburst, Rorschach, Lava Lamp, Hyperspace, Snowflake, Disco Floor, Tidal Sun, Electric Sheep, Retro TV, Ink Drop, Mandala, Bass Cannon and Tron Horizon. New effects behind them: mirror and kaleidoscope symmetry, Winamp-style spectrum bars, and a spectrum sunburst. Open G-Drop with Alt+K; click for the next preset, H for a random one, F for full screen.

- Gamp checks for a new version when it starts and every 6 hours while it's open.
- If an update can't install by itself (the download fails, or Gamp runs from the disk image or another place it can't replace itself), Gamp opens this download page so you can install it by hand.
- On a Mac, a failed update now always leaves your current Gamp working and reopens it.

- Media Library and G-Drop dock on the left when there's no room on the right.
- Long messages scroll in the player's display instead of being cut off.
- Your network's DLNA servers show up without clicking Search again.

- **Mac (Apple silicon, M1 and later):** `Gamp-v0.3.1-macOS-apple-silicon.dmg`
- **Mac (Intel):** `Gamp-v0.3.1-macOS-intel.dmg`
- **Windows:** `Gamp-v0.3.1-Windows-setup.exe`
- **Linux:** `Gamp-v0.3.1-Linux-amd64.deb` or `Gamp-v0.3.1-Linux-x86_64.AppImage`

The builds are unsigned: on a Mac, right-click › Open the first time; on Windows, More info › Run anyway. Gamp 0.3.0 offers this update by itself (right-click › Update to Gamp 0.3.1…).

## 0.3.0 (2026-10-17)

Connecting your music is now one click or one box, with no developer accounts or API keys.

- **Spotify (Premium):** click Connect and sign in. Liked Songs, playlists and search all work; you no longer need your own Spotify developer app.
- **SoundCloud:** search works without an account. To see your likes and playlists, paste your profile link (they need to be public). Pasted track, playlist and artist links still play.
- **Synology Audio Station:** type your QuickConnect ID, or just the NAS's name or IP. Gamp finds it at home and away by itself and fills in the DSM port.
- **Dropbox:** still needs an app key for now (one-click Connect is coming).

- Spotify songs play again (they were silent).
- Windows dock when you open them: the equalizer slots in under the player, the playlist goes at the bottom of the stack, and the Media Library and G-Drop dock to the right. Closing the equalizer pulls the playlist up so the stack stays together.
- DLNA servers on your network (Synology Media Server, Plex) show in the Media Library without having to click Search again.
- Errors in Settings (a wrong password, an unknown profile) now show in the player's display instead of nowhere.

- **Mac (Apple silicon, M1 and later):** `Gamp-v0.3.0-macOS-apple-silicon.dmg`
- **Mac (Intel):** `Gamp-v0.3.0-macOS-intel.dmg`
- **Windows:** `Gamp-v0.3.0-Windows-setup.exe`
- **Linux:** `Gamp-v0.3.0-Linux-amd64.deb` or `Gamp-v0.3.0-Linux-x86_64.AppImage`

The builds are unsigned: on a Mac, right-click › Open the first time; on Windows, More info › Run anyway. Gamp 0.2.0 updates itself (right-click › Check for updates…).

## 0.2.0 (2026-10-16)

G-Amp is now a fully native app, rebuilt from scratch in Rust: its own skin engine, audio engine and visualizers. No web view.

**New**
- Every Winamp window as its own small native window: player, equalizer, playlist, Media Library and the G-Drop visualizer (25 presets). Windows dock and snap; classic `.wsz` skins load as they are.
- Our own audio engine: 10-band EQ, gapless playback, sample-accurate seeking.
- SoundCloud: paste any track, playlist or artist link into Search to play it, no account needed.
- Spotify: Liked Songs, playlists and search use your own free Spotify app's Client ID (steps in Settings › Spotify). Search also finds your playlists.
- Updates itself: right-click › Check for updates…
- Media keys and Now Playing on macOS, Windows and Linux.

**Downloads**
- macOS: `macOS-apple-silicon.dmg` (M1 and later) or `macOS-intel.dmg`. Unsigned: right-click › Open the first time.
- Windows: `Windows-setup.exe`. Unsigned: More info › Run anyway.
- Linux: `.deb` (Ubuntu, Debian) or `.AppImage`.

