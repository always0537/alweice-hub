# Open the Hub from another device

The Hub listens only on its own computer (`127.0.0.1`). To open it from a phone or another computer, run a reverse proxy on the Hub's computer and tell the Hub the address of the proxy.

With Tailscale, follow the steps in the [README](../README.md#use-it-on-your-phone).

With [Caddy](https://caddyserver.com/), for example on the computer's address in your local network:

```
http://192.168.1.103:8080 {
    reverse_proxy 127.0.0.1:7800
}
```

```sh
alweice-hub config add proxy-origins http://192.168.1.103:8080
alweice-hub restart
```

Use your own port instead of 7800 if you picked another one.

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
