# Changelog

What changed in each release of LijnCtrl for Linux, newest first. Every release on the [Releases page](https://github.com/VoidedKN0X/LijnCtrl-Linux/releases) has the same notes, with the download and its SHA-256.

This file follows the release list in the app's AppStream metadata (`data/com.vknxworks.LijnCtrl.metainfo.xml`), which is what GNOME Software shows.

## v1.0.30 (2027-01-02)

**Fixed:** a typed departure time that doesn't exist, like 71:00, silently became the nearest one. Now the field turns red and nothing is searched until the time is right.

**Fixed:** tapping the hour or the minute of the departure time opens the on-screen keyboard.

**Improved:** With the phone on its side and the keyboard open, a long title takes one line instead of two, and the field you type in stays in sight in a few more cases.

**Under the hood:** the libraries for the connection to the keyring are up to date. When De Lijn sends LijnCtrl on to another address, that address is no longer told where it came from. A file that is being saved for the first time at the very moment it is read is no longer taken for a damaged one.

## v1.0.29 (2026-12-31)

**Fixed: a rare crash.** LijnCtrl could, rarely, close by itself while a window to save a file closed.

Nothing else in it is different to use.

Seen on a PC with the phone's system and made-up data: a file saved, cancelled and replaced; the line filter changed; API keys exported, and imported with a wrong password (nothing changed) and the right one; every page in German and French on a screen of 360 points; no processor time at rest in 30 seconds. On a Fairphone 6: the update from 1.0.28 with a PIN, a wrong and the right PIN, and three fresh starts. Not tried: real data from De Lijn, and the window to save a file on the phone itself. The crash was too rare to show that it is gone in the app itself.

## v1.0.28 (2026-12-30)

**Fixed: "Forgot PIN?" asks the keyring first.** When the phone's keyring stayed shut, what LijnCtrl keeps on the phone could already be erased although the app lock stayed on. Now nothing is erased until the keyring is open.

Checked on a PC with the phone's system and made-up data: "Forgot PIN?" with the phone's question refused, the keyring's question closed, not answered, and answered after 25 seconds, and with the PIN typed in the meantime; the pages on a screen of 360 points, in German and French, also with large text. On a Fairphone 6: updated from the last version with an app PIN, a wrong and the right PIN, five starts. Not tried: a real finger on the screen.

## v1.0.27 (2026-12-30)

**Fixed:** turning the app lock off could leave a De Lijn key that was saved at that very moment unreadable. It is now kept.

**Better with large text:** stop names go on in more lines instead of being cut off; in the list of departures and on the page of a line the time stands below the name, so its words no longer break.

**Better in German, French and Dutch:** the last lines of the page about you are translated, and a German date to pick from has its dot.

Checked on a PC with the phone's system and made-up data: the app lock turned off while a key was saved again and again; the pages in German and French with large text and long names; the app lock turned on and off with both keyring services; 400 starts one after another, half of them with the app lock on and half on one processor core. On a Fairphone 6: updated from the last version with an app PIN, a wrong and the right PIN, five starts. Not tried: a real finger on the screen.

## v1.0.26 (2026-12-30)

**Fixed:** a PIN typed while the phone asks for the keyring's password now says "Waiting for the keyring", and LijnCtrl opens by itself after the answer. Before, the page could stand still.

**Better with large text:** the names of stops, places and lines go on in a second or third line instead of being cut off, also in the title of a page, and the names in the tab bar are shown whole.

Checked on a PC with the phone's system and made-up data: the keyring's password asked and answered late, also with a PIN typed in the meantime; the pages in German with large text and long names; 400 starts one after another, half of them with the app lock on and half on one processor core. On a Fairphone 6: updated from the last version with an app PIN, a wrong and the right PIN, five starts. Not tried: a real finger on the screen.

## v1.0.25 (2026-12-30)

Large text: a planned trip, its steps and the list of trips now fit the screen instead of being wider than it; the time and length of a trip go under each other, the text of each step gets more lines, the button for the map no longer covers the words about the live bus, and a train's time goes below where it goes. On its side, the page for your PIN starts at the top and goes back there after a wrong PIN, so you see "Wrong PIN".

## v1.0.24 (2026-12-30)

A long name at the top of a page gets a second line, so more of it shows. At twice the text size, the list of stops near a place no longer runs past the edge of the screen in German, and its buttons are back in view. With a real keyboard, Enter on the lock page gives your PIN instead of typing a digit once more. "Forgot PIN?" says what it waits for, and erases nothing when LijnCtrl was opened or locked again in the meantime.

## v1.0.23 (2026-12-29)

Moving the map of a line to the right with one finger moves the map, also with a quick drag. Before, a quick drag closed the page. From the left edge of the screen, and beside the map, the swipe still goes back.

Checked on a PC with the phone's system, a made-up server and a stand-in for the touch screen: moving the map slowly and quickly, zooming it in and out with two fingers, a second finger that comes later, swiping back from the edge and beside the map, the map under Nearby, typing in low windows at normal and twice the text size, and 100 starts in a row. Checked on a Fairphone 6, also with a made-up server: the update from 1.0.22 with an app PIN, a wrong PIN and moving the map of a line. Not tried: a real finger.

## v1.0.22 (2026-12-29)

**Better:** The sheet with the stops near you fits a low screen and follows your finger; held sideways it no longer covers the header. Typing with the phone on its side: when the keyboard leaves only a low strip of the window, the search keeps its field and the cursor in sight, and the header steps aside. A question you type in keeps the cursor when the keyboard opens.

With large text, the page of a stop, You, the note on the map and empty pages are shown whole.

The PIN of the app lock and your key are kept more carefully: when the phone's storage is full or its keyring doesn't take a new PIN, LijnCtrl says so and your old PIN keeps working. Both also stay when the phone's keyring service, gnome-keyring, is replaced by its successor oo7. A rare case in which the app wouldn't have opened is gone; it was found by reading the code and never seen in LijnCtrl.

Found by testing on a PC with the phone's system, and checked there with made-up stops: typing in windows as low as the keyboard leaves, at normal and twice the text size, all pages upright and sideways, and 100 starts in a row. Checked on a Fairphone 6, also with made-up stops: the sheet pulled up and down, the update from 1.0.21 with an app PIN and a stand-in for the fingerprint reader, a wrong PIN, and changing the PIN. Not tried: a real finger, and turning the phone itself.

## v1.0.21 (2026-12-27)

On the Stops tab, a tap on the disruption line in the card of your second or a later stop shows the disruption; it opened the trip instead.
- **Fixed:** The text of a disruption stays open while you read it. It folded up by itself within ten seconds, each time the departures were updated.
- **Fixed:** After a tap on a message or a button, a stop page or your Stops could jump up by themselves when new times came in.

## v1.0.20 (2026-12-27)

**Better:** The calendar you choose a date in is now in the language of the app; before, its months and weekdays were in English and the week began on Sunday. With very large text the welcome page is no longer wider than the screen, and its buttons show all their words. When you turn on "Unlock with fingerprint" and leave Settings before you touch the reader, the question for your finger ends; before, it went on, and a later touch still turned it on.

Checked on a PC with the phone's system: the calendar in four languages, the welcome page and the pages for the keys with very large text, and the fingerprint with a stand-in reader; all against a made-up server. Checked on a Fairphone 6, against a made-up server on the phone itself: the update keeps your PIN and your key, a wrong PIN is refused, the app locks when another app covers it, choosing a day in another month in the calendar, in English and in German with very large text, and the lock page in German with very large text. Not tried: a real finger, a screen reader.

## v1.0.19 (2026-12-26)

Changing the PIN: when LijnCtrl locked between your current and your new PIN and was opened with a fingerprint, it went on without asking for the current one, so a new PIN could be set without it. It starts at the current PIN again now.

Checked on a PC with the phone's system: locked at the new PIN, opened with a stand-in fingerprint reader; the current PIN is asked, a new one is refused, the old one still opens LijnCtrl. Checked on a Fairphone 6: the update keeps the PIN; a wrong PIN is refused. Not tried: a real finger.

## v1.0.18 (2026-12-26)

The menu of a saved stop stays open. The Stops page drew itself anew every 10 seconds, and the open menu went with it, so it closed by itself or seemed not to open. The page now waits until you close the menu and is up to date again at once. This was also in 1.0.17: seen on a PC and in one of two rounds on the phone.

A tap during a refresh could do nothing: the button under your finger was replaced at that moment (shown on a PC with the phone's system). The pages now wait until your finger is up.

In large text the pages fit the screen: at twice the size, the Stops page was wider than the screen and cut at the right edge. Delays and times stand under each other then, destinations get up to three lines, and long menu lines are broken in two instead of being cut.

Turning on "Unlock with fingerprint" asks for your PIN first now, so that nobody else can add a finger as a way in. When a fingerprint is added to or removed from your phone, fingerprint unlock turns off, and the lock page says so. The fingerprint reader is given back when you leave LijnCtrl, and the question comes back by itself when you return.

The page that asks for your PIN in Settings has a back button now. Leaving it while the PIN is being checked turns nothing on or off afterwards, and when the lock comes on during that check, it stays on.

A setting that can't be saved is said now, and saving your stops to a file no longer cuts an older file short when the storage is full. When your keys can't be saved to a file, the older file stays as it was. A screen reader now says the name of the delete key on the PIN page.

Known: at twice the text size, a very long destination next to a long delay still ends in "…".

Tried on a Fairphone 6 with made-up departures and a stand-in fingerprint reader: the update with a PIN, the lock, the menu opened many times in a row, left open and closed again, removing a stop, large text in Dutch and German. Moving a stop and leaving the menu open for a minute were tried on a PC with the phone's system. Not tried: a real finger.

## v1.0.17 (2026-12-25)

an alert that couldn't be saved (a full phone) is told; until now the app said "Alert set", and no notification came. Nothing is exported while your saved stops can't be opened: that file would have been one without them. Importing a file without stops and lines first says that it removes the ones you have. When the next moment to look at an alert can't be saved, it is remembered while LijnCtrl runs, so it doesn't look, and ask De Lijn, again and again. Seen on a phone: the message when an alert can't be set. Only checked in the code: the one when it can't be cancelled, the export, the import and the waiting after a failed save.

## v1.0.16 (2026-12-25)

Saved stops, lines and routes that are still an ordinary file, because this phone's keyring didn't answer when they were first saved, are encrypted as soon as it does, instead of at the next change or start (going by the code; at the next start it was seen). The list of lines, which can be fetched again, is only kept encrypted. "Start empty" goes on only when the saved stops that couldn't be read are really set aside; before, a failure there wasn't told, going by the code. The keys of the PIN page stay in place while its text changes; at large text, taps could miss. New: short vibrations on tabs, switches and PIN keys, and a firmer one for a wrong PIN, in the same places as on Android. They follow the phone's own feedback setting. Fingerprint not tried.

## v1.0.15 (2026-12-25)

A damaged file on this phone (settings, saved stops or API key) no longer makes LijnCtrl start over without a word: what can still be read stays, the damaged file is kept as a copy, and you are told once. Changing or removing your API key says so when it couldn't be saved, and then the old key stays. Trip guidance sends its notification again only when the text changes. Your position on the map is only followed while LijnCtrl is in front of you and unlocked; trip guidance and alerts keep running. What you were typing stays when the app locks. **Security:** when the app lock's own file is damaged or gone, LijnCtrl stays locked with your PIN, or waits for the phone's keyring. While the app is locked, open menus and windows are hidden too.

## v1.0.14 (2026-12-24)

**New:** Export and import your API keys (Settings), in a file that is always encrypted with a password you choose, so another device doesn't need them looked up again. The file and its password work between LijnCtrl for Android and LijnCtrl for Linux, also on the first page of a new install.
Fixed: the app lock now covers everything of LijnCtrl, open dialogs included. After unlocking, what was open and typed is still there.
Fixed: opening a menu no longer counts as leaving the app, so it doesn't lock LijnCtrl.

## v1.0.13 (2026-12-24)

New: Go home and Go to work as their own icons among your apps.
Fixed: when this phone's keyring is slow or doesn't answer, LijnCtrl waits for it and goes on by itself. It no longer asks for your API key again, and your saved stops stay.
Fixed: a PIN that couldn't be checked no longer counts as a wrong one, and the app says so.
Fixed: turning the app lock off only happens when your keys can be read without it.
Fixed: the wait after wrong PINs goes on while the app is closed, and doesn't start again.

## v1.0.12 (2026-12-23)

"Forgot PIN?" now erases everything LijnCtrl keeps on this phone (API keys, Home and Work, saved stops and lines, recent routes, reminders, settings) and says exactly what goes, as on Android; cut off halfway, it finishes at the next start.

## v1.0.11 (2026-12-23)

New: leave reminders. Choose a time and the days for the way to work and for the way home, and LijnCtrl reminds you to leave; tap the notification to see the route. With Transitous on, it also names the first departure. You'll find them on the Plan tab once Home and Work are set. If the phone is asleep at that time, the reminder comes when it wakes, up to an hour late.

## v1.0.10 (2026-12-23)

Pages and names are no longer cut off with large text. "Forgot PIN?" deletes your API keys first and takes the app lock off last; if it is interrupted, LijnCtrl finishes it at the next start. "Source code" and "Report a bug" now open this app's own page.

## v1.0.9 (2026-12-22)

**Changed:** With NtfyCtrl installed and switched on, LijnCtrl no longer stays running for disruption alerts: NtfyCtrl wakes it every half hour for the check. The Stops tab uses about half the processor time it did, or less (the ring no longer fills up again every ten seconds), and departures are not fetched while LijnCtrl is behind another app. Tapping the tab you are on scrolls back to the top; messages at the bottom wrap instead of being cut off.

## v1.0.8 (2026-12-18)

The app lock is harder to get around: it stays on when its settings file is removed, the wait after wrong PINs survives a restart, the app locks when the phone's screen locks, and Forgot PIN asks for the phone's password first. Messages appear above the tab bar. On Nearby, the button to find stops near you is visible right away instead of being cut off.

## v1.0.7 (2026-12-16)

Final review on a real phone: layout and text fixes (labels no longer cut off, in all four languages), lower idle CPU use where found, and screenshots for GNOME Software. Details in the commits.

## v1.0.6 (2026-12-15)

The floating tab bar sits lower: 12 px above the bottom edge instead of higher up, with lists, mini player, buttons and toasts moved along.

## v1.0.5 (2026-12-15)

Full review: memory leaks fixed, lower idle battery use, smoother scrolling with the Android blur, text grows with the system text size, no keyboard popping up on page open, a "Run in the background" switch where the app can run in the background, translations and dates in your language, and many smaller look and stability fixes.

## v1.0.4 (2026-12-14)

Screens line up with the Android app: content and top bars 20 px from both edges, no doubled top bar padding.

## v1.0.3 (2026-12-14)

The Ctrl Tonal look of the Android app: colours from one tone (colour from the system accent by default), floating tab bar, new cards and top bars, new app icon, system fonts. Departure ring and route lines follow the new colours.

## v1.0.2 (2026-12-13)

The app could make two encryption keys at once and lose data sealed with the first; background checks could hang the first time they needed the keyring.

## v1.0.1 (2026-12-13)

Background checks could hang the first time they needed the keyring.

## v1.0.0 (2026-12-13)

First release.
