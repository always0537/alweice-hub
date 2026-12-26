# Devices

What to look after on the phones, tablets and computers you open the Hub's web app on, so that
someone who picks one up cannot get into the Hub.

## Keep the password out of your browser

The Hub locks the web app when you leave it alone. That keeps out someone who gets hold of your
device, but only if they do not know the Hub's password. If your browser or password manager has
saved the password and fills it in without asking who you are, anyone holding the device can
sign in with it, and the lock does not stop them: whoever has the password counts as you.

**Say no when the browser offers to save it.** The Hub's sign-in field asks browsers not to save
the password, but a browser may offer to anyway. When it does, choose the answer that never saves
it for this site (in Chrome and Edge, **Never**).

**Delete it if it is already saved.** Open your browser's saved passwords, find the Hub's address
(for example `http://127.0.0.1:7800`, or the address you open the Hub at), and delete that entry.

**If you must keep it saved, make the browser ask who you are before filling it in** (fingerprint,
Face ID or Windows Hello). Where to turn this on differs on each browser, so follow the one you
use:

> Not verified on a device yet: the places below are where these settings are described to be,
> but they have not been checked on a device. Browsers move their settings; if yours is not
> there, search the browser's settings for "password".

- **Chrome on a computer:** open `chrome://password-manager/settings` and turn on **Use Windows
  Hello when filling passwords** (Windows) or **Use your screen lock when filling passwords**
  (macOS).
- **Chrome on Android:** **Settings** › **Google Password Manager** › **Settings**, and turn on
  verifying it is you before filling in a password, if the phone offers it.
- **Chrome on iPhone and iPad:** Chrome asks for Face ID, Touch ID or the passcode before it fills
  in a saved password when the device has a passcode set; set one in the device's **Settings** ›
  **Face ID & Passcode** (or **Touch ID & Passcode**).
- **Edge on a computer:** open `edge://settings/passwords` (**Settings** › **Profiles** ›
  **Passwords**) and, under signing in, choose to ask for your device password (Windows Hello)
  before filling in passwords.
- **Safari (iCloud Keychain) on iPhone and iPad:** filling in a saved password asks for Face ID,
  Touch ID or the passcode when the device has a passcode set; set one in **Settings** ›
  **Face ID & Passcode** (or **Touch ID & Passcode**).
- **Safari (iCloud Keychain) on a Mac:** in **System Settings** › **Touch ID & Password**, turn on
  **Use Touch ID for AutoFill** (on a Mac with Touch ID). Safari's **Settings** › **AutoFill** ›
  **User names and passwords** controls whether it fills passwords in at all.

## Delete old fingerprint unlock entries

Each time you sign in to the Hub again on a device (after signing out, after 30 days without
using it, after it was removed from **Settings** › **Devices**, or after the Hub's password
changed), the Hub counts it as a new device, and fingerprint unlock has to be set up again. The
passkey set up before stays in the device's passkey store: the Hub no longer accepts it and never uses it to
unlock, it only takes up a place in the list. You can delete it.

Each one is named `Alweice Hub (<device name>)`, where the device name is the one the device had
on the Hub's **Settings** › **Devices** list when fingerprint unlock was set up (for example
`Alweice Hub (Chrome on Windows)`). If the device shows **Fingerprint on** in the list, the
newest entry is the one in use; the others are old. If you delete the one in use by mistake,
fingerprint unlock stops working on that device, but the Hub still offers it on the lock screen:
choose **Use password instead**. To get fingerprint unlock back, remove the device in the Hub's
**Settings** › **Devices** (this signs it out), sign in on it again and choose **Set up** when the
Hub asks.

Where passkeys are deleted depends on where the device keeps them; follow the one you use:

> Not verified on a device yet: the places below are where these settings are described to be,
> but they have not been checked on a device. Systems move their settings; if yours is not there,
> search the system's or browser's settings for "passkeys".

- **Windows Hello (Windows 11):** **Settings** › **Accounts** › **Passkeys**. Find the
  `Alweice Hub (…)` entry, open its **⋯** menu and choose **Delete passkey**.
- **iCloud Keychain (iPhone, iPad, Mac):** open the **Passwords** app (on older systems,
  **Settings** › **Passwords** on iPhone and iPad, or **System Settings** › **Passwords** on a
  Mac). Find the entry for the Hub's address (for example `localhost`) whose user is
  `Alweice Hub (…)`, open it and choose **Delete Passkey**.
- **Google Password Manager (Android, Chrome):** on Android, **Settings** › **Google** ›
  **Autofill** › **Google Password Manager**; in Chrome on a computer,
  `chrome://password-manager/passwords`. Find the entry for the Hub's address, open it, and
  delete the passkey named `Alweice Hub (…)`. Chrome on Windows without Google Password Manager
  keeps passkeys in Windows Hello (above); `chrome://settings/passkeys` lists them too.
