# Updates

## Install an update

In the web app, **Settings > Machines** shows when a new version is out and has an **Update** button for each computer. Conversations that are working are asked to stop first, and they go on after the update.

In a terminal:

```sh
alweice-hub update
```

This installs the new version right away. Open conversations come back by themselves; open terminals end.

The Hub never installs an update of itself without you.

## When an update fails

The installed version and its database are put back, and your settings stay as they are. If the Hub was running, it runs again. You can try again later.

## Looking for new versions

The Hub looks for a new version when it starts, every few hours after that, and when you open **Settings > Machines**. `alweice-hub status` shows what it found.

To stop it, for example on a computer that should not reach the internet:

```sh
alweice-hub config set update-check off
alweice-hub restart
```

## What is checked

`alweice-hub update` checks the signature of the release with the public key in the installed version, then the SHA-256 of each file, and only then installs them. The install command checks the SHA-256 only.

If the signing key ever changes, `update` refuses the release and says so. Run the [install command](../README.md#install) once; `update` works again after it.

## Going back to an older version

Neither `update` nor the install command installs an older version over a newer one. To go back:

1. Run `alweice-hub uninstall --purge`. **This deletes your data.**
2. Run the install script that is attached to the GitHub Release of the older version.
