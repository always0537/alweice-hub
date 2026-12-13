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
