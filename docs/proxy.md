# Opening Alweice Hub from another computer: safety and troubleshooting

The steps are in the README, under "Open from another computer". This page is what to keep in
mind, and what to do when it does not open.

## Safety

- **Use `tailscale serve`, not `tailscale funnel`.** Funnel opens the hub to the whole internet.
- **An `http://` address sends the password unencrypted.** With Caddy (or another proxy) on an
  `http://` address, anyone who can watch the network can read the password as you sign in.
- **Everyone the proxy lets in can try passwords.** After 5 wrong passwords, everyone, you
  included, is locked out of signing in for 60 seconds. What keeps people out is the password
  and the proxy's own access control.

See [security.md](security.md) for how the hub guards its port.

## The browser shows `BAD_HOST`

`proxy-origins` does not list the address you opened, or the core was not restarted after you
changed it:

```sh
alweice-hub config list
alweice-hub config add proxy-origins <address>
alweice-hub restart
```

## The proxy's own sign-in expires (Cloudflare Access and the like)

A proxy with its own sign-in sends the browser to its sign-in page once that sign-in expires.
The web app notices on its next request and loads the page again, which takes the browser
there; after signing in, it comes back to the hub. Installed as an app (PWA), where there is no
way to reload by hand, the page says the sign-in expired and offers **Reload** when it cannot
do it by itself.
