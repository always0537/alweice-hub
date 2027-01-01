# Notifications

The Hub can show a system notification on your phone or computer when a conversation needs you,
is done, or has failed, when the Hub has updated plugins by itself or couldn't, when an update
of the Hub you started has ended, and when a schedule could not run, also while the Hub's page is
closed. Each device is turned on by itself; this page says how, what it needs, and why a device may
stop getting them.

## Turn them on or off

On the device you want notifications on, open the Hub, choose **Settings** at the bottom of the
sidebar, and under **This device** choose **Turn on notifications**. Allow notifications when the
browser asks. A notification saying `Notifications are on for this device.` shows at once: that
is how you know it works. To stop them on that device, choose **Turn off** in the same place.

There is one switch per device. Once on, the device gets all of these:

- **Needs you**: an agent is waiting for your answer.
- **Done**: a conversation finished its turn.
- **Failed**: a conversation stopped with an error, or at its usage limit.
- **Plugins**: the Hub updated plugins by itself, or couldn't (see [Plugin updates](#plugin-updates)).
- **Hub updates**: an update of Alweice Hub that you started in the web app is done, or didn't
  work and why, on this computer or on another machine. Clicking it opens the Hub.
- **Schedules**: a schedule could not start this time, or its check went wrong. It shows the name of
  the schedule and `Failed`. You hear of the same problem only once. Click it to see why. When its
  machine is offline and can't be connected, it shows `Waiting for` and the name of the machine, once:
  the schedule runs when the machine is back.

Conversations that work for another one, its workers, notify only in a few cases (see
[Teams](#teams)).

A notification about a conversation shows only its title and `Needs you`, `Done`, `Failed` or
`Failed · usage limit`; for a conversation on another machine, that is followed by the machine's
name (for example `Needs you · dev-box`, see below). It never shows what was said in the
conversation. The device that has that conversation open in front of you shows nothing; and when
you open a conversation on a device, its notifications on that device go away.

Each row of **Settings** › **Devices** says whether that device has notifications on
(`Notifications on` or `Notifications off`). You cannot turn another device's notifications off
from here; to cut a device off, remove it from **Settings** › **Devices** (this signs it out).

## Teams

In a team, one conversation, the lead, has others work for it. What the workers finish or ask for
goes to the lead, so it is the lead that notifies you:

- **Needs you** and **Failed** come at once.
- **Done** comes once, when the whole team has stopped and the lead has read the last report. While
  a worker is still working or waiting for an answer, the lead finishing a turn of its own does not
  notify. A worker that only has background tasks left does not hold it back.
- When the usage limit stops the lead too, you get one `Failed · usage limit` from the lead, however
  many conversations of the team it stopped. When it stops only workers, the lead is told and you
  get nothing.

A worker notifies by itself in three cases:

- You sent it a message: the turn that answers you notifies.
- Its lead has ended.
- It needs an answer from you: the lead handed it to you or did not answer, or only you may answer.

## Plugin updates

Every hour the Hub looks in your marketplaces for newer versions of your plugins, and installs them
by itself. To keep a plugin at its version, turn off the plugin's **Auto-update** in **Settings** ›
**Plugins**. A marketplace's **Auto-update** only stops the hourly look: a newer version found when
you open that page or choose **Refresh** is still installed. The Hub tells you what came of it:

- **Updated**: `Plugins updated`, with each plugin and its new version, for example
  `dev-team 3.7.0, jira 1.14.0`. What was updated together comes in one notification. When an agent
  can't use the new version, the plugin is turned off there and the notification says so:
  `qadb 1.4.0 (turned off in Codex)`.
- **Not updated**: for example `Couldn't update qadb`, with the reason, or
  `Couldn't check agent-plugins for updates` for a marketplace. The Hub tries again every hour, so
  something that may pass, such as a failed download, is told only after 24 hours without success.
  What won't pass by itself, such as a new version that can't be installed, is told at once. You
  hear of the same problem only once.

Clicking it opens the **Plugins** page of the machine it is about. Updates you start yourself with
**Update** or **Update all** don't notify.

## Conversations on other machines

Conversations on the other machines added to this Hub (the ones under **Settings** ›
**Machines**) notify too, those in a team as described above. Each conversation notifies from one
Hub only: the one it was started from, or the one that took it over since. Every device that
turned notifications on at that Hub gets them, and no other device does. So for a conversation you
started from here on another machine, turn notifications on here; that machine needs nothing turned
on for this.

- The notification says the machine after what happened, for example `Needs you · dev-box`. It
  uses the machine's name at the moment the notification shows; renaming the machine later does
  not change a notification already shown.
- Clicking it opens that conversation on that machine.

In these cases such a notification does not come, does not come again, or comes late, and
nothing is broken:

- **The conversation belongs to another Hub:** it was started from that machine's own Hub or from
  another one, or was taken over there. It notifies the devices turned on at that Hub.
- **The Hub the conversation belongs to is off, or not connected to the machine:** the
  conversation does not notify at all. No other Hub sends its notifications instead, not even the
  one on the machine it runs on.
- **The machine is offline**, or the sidebar says its version doesn't match this Hub's: nothing
  comes from it until it is connected again.
- **After reconnecting to the machine, or after this Hub restarts**, nothing shows again for what
  happened before it connected.
- **The connection to the machine drops for a moment and comes back by itself:** what happened
  meanwhile still shows, only a little later.
- **The Alweice Hub on that machine is too old:** its conversations do not notify. Update Alweice
  Hub on that machine.

## Plugins on other machines

A Hub also tells of the plugins that the Hubs on its other machines update by themselves, with the
machine after the title: `Plugins updated · dev-box`. This differs from conversations: every Hub
connected to that machine notifies its own devices, and so does the machine's own Hub. A device
that has notifications on at two of them gets the notification from both.

What happened while this Hub was not connected to the machine is not told later, unless the
connection only dropped for a moment and came back by itself. Nothing comes from a machine whose
Alweice Hub is too old: update it there.

## What it needs

**An HTTPS address, or `localhost`.** Browsers only allow notifications on a secure address. An
`http://` address through a proxy (for example Caddy in front of the Hub) cannot turn them on;
the Hub says `Notifications need an HTTPS address.` there. Use the HTTPS address of
`tailscale serve` instead (see [docs/proxy.md](proxy.md)).

**A supported browser.** These are the ones the Hub is made to work with:

- Chrome and Edge on a computer.
- Chrome on Android.
- On iPhone (iOS 16.4 or later), the Hub opened from the Home Screen.

Others (Firefox, Safari on a Mac, iPad) are used when they work, but are not promised. A browser
that cannot show notifications at all says `This browser can't show notifications.`

## On iPhone

Safari on iPhone does notifications only for a site added to the Home Screen and opened from
there:

1. Open the Hub in Safari, tap **Share**, then **Add to Home Screen**.
2. Open Alweice Hub from the Home Screen icon and sign in again: the Home Screen Hub does not
   share its sign-in with Safari.
3. Turn notifications on in **Settings** › **This device** as above.

> Not verified on a device yet: the following have not been checked on an iPhone. A newer
> notification of the same conversation may not replace the older one, and opening the
> conversation may not take its notifications away. Not showing a notification while you are
> looking at that conversation may make iPhone end the subscription; if notifications stop,
> turn them on again.

## Who carries them

Notifications go out through the push service of the browser's maker: Google (Chrome, Android),
Microsoft (Edge), Apple (iPhone), and Mozilla for Firefox. Those services see when a
notification is sent, how big it is, which device it goes to, and the Hub's public IP address.
They do not see what it says: the Hub encrypts it, and only that browser can read it. No account
is needed; the Hub makes the key it identifies itself with the first time it needs one.

## When a device stops getting them

Notifications go with the device's sign-in: whatever signs the device out stops them too, for
example signing out on it, or removing it from **Settings** › **Devices** on another device.
Changing the Hub's password (`alweice-hub password set`) and 5 wrong passwords on the lock screen
sign devices out as well (see [docs/security.md](security.md) for how sign-ins end).

One of these comes without warning: a device that has not opened the Hub for 30 days is signed
out, and the Hub does not tell you beforehand. Open the Hub on each device you want
notifications on at least once a month.

Signing in again on the same browser at the same address connects its notifications again by
itself: there is no need to turn them on again.

## Not getting them

- **The browser is closed on a computer.** A computer's browser that is fully closed gets
  nothing. Look for the browser's setting that keeps it running in the background after it is
  closed.
- **Do Not Disturb or Focus.** The system's Do Not Disturb or Focus mode holds notifications
  back, and the Hub cannot tell.
- **Blocked in the browser.** When the browser blocks the Hub's notifications, **Settings** ›
  **This device** says
  `Notifications are blocked for this site. Allow them in your browser's site settings, then try again.`
  Allow them again in the browser's settings for the Hub's site.
- **The push service ended the subscription.** On that device, **Settings** › **This device**
  then says `Notifications stopped on this device.`; choose **Turn on notifications** again.
- **A conversation on another machine.** See
  [Conversations on other machines](#conversations-on-other-machines) for when those do not come.
- **Sending failed.** Why a notification could not be sent is written only to the Hub's log
  (`logs/core.log` in the Hub's data folder); the web app does not show it.

## While a device is offline

The push service keeps a device's notifications for up to 24 hours. When the device comes back
online, it gets only the newest notification of each conversation and of each schedule, but every one
about plugins.

## Turn them on in one place per computer

Turning notifications on in two places on one computer (say at `localhost` and at the proxy's
address, or in both Chrome and Edge) shows every notification twice. Turn them on in only one
place on each computer.
