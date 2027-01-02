# Install, settings and uninstall

The steps to get started are in the [README](../README.md#install). This page is for when you want to know more, or want something other than the defaults.

## What the install command does

It downloads the executable for your computer from the GitHub Release, checks its SHA-256 and installs it into `~/.alweice-hub/bin/` (`%USERPROFILE%\.alweice-hub\bin\` on Windows). It adds that folder to your PATH, turns on starting at login, and starts the Hub in the background. It asks nothing, so it also runs over SSH without a terminal.

Each user of a computer has their own Hub.

The executables are not code-signed, so Windows SmartScreen or your antivirus may warn about them.

## Another port

The Hub uses port 7800. To pick another one at the first install:

```sh
curl -fsSL https://always0537.github.io/alweice-hub/install.sh | sh -s -- --port 7900 --with-web
```

```powershell
$env:ALWEICE_HUB_PORT = '7900'; $env:ALWEICE_HUB_WITH_WEB = '1'
irm https://always0537.github.io/alweice-hub/install.ps1 | iex
```

`auto` instead of a number takes the first free port from 7800 to 7899.

To change it later:

```sh
alweice-hub config set port 7900
alweice-hub restart
```

## Without the web app

Leave out `--with-web` (or `ALWEICE_HUB_WITH_WEB`) on a computer you only use from another Hub. You can add and remove the web app later, without a restart:

```sh
alweice-hub web install
alweice-hub web uninstall
```

## Repair

Run the install command again. It installs the latest version over the installed one and puts back what is missing, such as the PATH entry. Your settings and your data stay.

## The command is not found

Open a new terminal: one that was already open does not know the new PATH yet. Over SSH without a login shell (`ssh host 'alweice-hub status'`), use the full path, `~/.alweice-hub/bin/alweice-hub`. For fish and other shells that do not read `~/.profile`, add `~/.alweice-hub/bin` to the PATH yourself.

## Start and stop

```sh
alweice-hub status
alweice-hub stop
alweice-hub start
alweice-hub restart
```

After a restart, open conversations come back by themselves. Open terminals end.

## An agent is not found

**Detected CLIs** in **Settings > Agents** shows the agents that are on the PATH of the Hub. An agent you installed a moment ago may not be there yet.

On Windows, open a new terminal and run `alweice-hub restart`.

On Linux, systemd starts the Hub, and it does not know folders such as `~/.local/bin`, where Claude Code installs itself. Open a new terminal, check that the agent starts there, and give its PATH to systemd:

```sh
mkdir -p ~/.config/environment.d
echo "PATH=$PATH" > ~/.config/environment.d/alweice-hub.conf
systemctl --user daemon-reload
alweice-hub restart
```

Then press **Scan again**.

## Starting at login

On Windows the Hub starts when you log in. On Linux it is a systemd user service that starts at boot and keeps running after you log out, if your system allows that. If not, the install prints the command that turns it on:

```sh
sudo loginctl enable-linger <user>
```

Without systemd (WSL1, many containers) the Hub works but does not start by itself: run `alweice-hub start` after a reboot.

To turn starting at login off:

```sh
alweice-hub config set autostart off
```

## Uninstall

```sh
alweice-hub uninstall
```

This removes the Hub, its login start and its PATH entry. Your data stays in `~/.alweice-hub`, and a new install uses it again. To delete the data too, add `--purge`.

On Linux, uninstall does not turn linger off; it prints the command for it.
