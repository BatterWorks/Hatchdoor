---
tags: [type/how-to, topic/deployment, topic/security]
---

# How to put Hatchdoor on the internet

To open your notes away from home, or to let in an agent that runs somewhere else, give Hatchdoor an `https://` address. Hatchdoor does not do HTTPS itself. A second program in front of it does: a reverse proxy, which takes visitors in at your own domain name and hands them on, or a tunnel, which does the same through somebody else's servers.

This page has one recipe for each of the common ones. Each was run with Docker on Linux as it is written here, and visited from another network.

If only you need your notes away from home, a VPN is the smaller step. Hatchdoor then stays closed to everybody else, and [[#Tailscale]] is the recipe for it.

## What protects it

Anyone can find a server on the internet, and somebody will try passwords on it. Keeping the address to yourself does not help, because most `https://` names end up on a public list of certificates. This is what stands in their way:

- **A password is not enough.** Every sign-in also asks for [[The security model#The code from your phone|a code from a phone]]. Leave **Everyone needs a code from their phone** on.
- **Guessing is slow.** After ten wrong tries an address [[The security model#Wrong guesses|has to wait]] before each next one.
- **Nothing secret travels in the open.** Once Hatchdoor knows your proxy, it takes HTTPS only from outside your home, from browsers and agents alike. Every recipe here tells it.
- **Each agent has a key of its own**, which [[The security model#Agent keys|never does more than its person]] and which you can cancel.
- **You can see what happens.** **Settings** → **Security** counts the wrong tries. [[The security model#Security lines in the log|The log]] has a line for each, and a tool such as fail2ban can read those and block the address in your own proxy or firewall. Behind a Cloudflare Tunnel, block it at Cloudflare: your own firewall sees only the tunnel.

Your part is to keep Hatchdoor and the proxy up to date, to choose a password you use nowhere else, and to [[Understand where your data lives|back up]] your notes and the state folder. Hatchdoor does not stop a flood of requests. That is for the proxy, or the company behind the tunnel.

A stranger who finds the address can open the sign-in page, this manual and the health checks, which show nothing of your notes: [[The security model#What's open without signing in]].

## Pick one

| | You need | Good to know |
| --- | --- | --- |
| [[#Caddy]] | A domain name, and ports 80 and 443 of your router | The shortest. Choose this one if you run no proxy yet. |
| [[#nginx]] | The same | You write its settings file yourself. |
| [[#Traefik]] | The same | Fits when you already run it for other apps. |
| [[#Nginx Proxy Manager]] | The same | You set it up in the browser. |
| [[#Cloudflare Tunnel]] | A domain name at Cloudflare | No port to open. Cloudflare can read what passes through. |
| [[#Tailscale]] | A Tailscale account | No domain name and no port to open. For your own devices, or for everyone with [[#Open it to everyone with Funnel|Funnel]]. |

If one of them is already running, go to [[#With a proxy you already have]].

## Get the address ready

Caddy, nginx, Traefik and Nginx Proxy Manager need this. A tunnel and Tailscale don't.

1. At the company where you have your domain, make an `A` record for a name such as `notes.example.com` that holds the public address of your home. Use that name wherever this page says `notes.example.com`.
2. In your router, forward ports 80 and 443 to the computer that runs Hatchdoor. Port 443 is for your visitors. Over port 80 the proxy sends them on to `https://`, and some proxies also need it for the certificate, the file that proves to a browser that the address is yours.

> [!warning] Never forward port 42824
> That is Hatchdoor's own port, without HTTPS. The proxy reaches it from inside, so nobody else needs it.

Make no `AAAA` record (an IPv6 address) for the name, unless you know that your containers have IPv6. Without it, Docker shows the proxy one local address for all IPv6 visitors, and Hatchdoor takes every one of them for somebody at home.

## Give the proxy a fixed address

The recipes for Caddy, nginx, Traefik, Nginx Proxy Manager and Cloudflare Tunnel start with these two steps. They build on the `compose.yaml` of [[Install Hatchdoor with Docker Compose]]. Hatchdoor believes what one address says about its visitors, so the proxy has to keep the same one.

1. Add this to the end of `compose.yaml`, against the left margin. It gives the containers a small network of their own. Docker hands out the upper half of its addresses and leaves the lower half to you:

   ```yaml
   networks:
     default:
       ipam:
         config:
           - subnet: 172.30.42.0/24
             gateway: 172.30.42.1
             ip_range: 172.30.42.128/25
   ```

2. Add this line to `.env`. It names the trusted proxy:

   ```text
   HATCHDOOR_TRUSTED_PROXY=172.30.42.2
   ```

Do not start anything yet. The recipe says when.

If Docker later says "Pool overlaps with other one", another network of yours already uses these addresses. Write `10.123.42` in place of `172.30.42` in every line.

Your `ports` line for 42824 can stay as it is. Only the one address you named is believed, so nobody who opens that port from your home network can pretend to be somebody else.

## Caddy

1. Do [[#Get the address ready]] and [[#Give the proxy a fixed address]].
2. Make a folder `caddy` next to `compose.yaml`, with a file `Caddyfile` in it:

   ```text
   notes.example.com {
       reverse_proxy hatchdoor:42824
   }
   ```

3. Add this to `compose.yaml`, under `services:` and beside `hatchdoor:`:

   ```yaml
     caddy:
       image: caddy:2
       restart: unless-stopped
       ports:
         - "80:80"
         - "443:443"
       volumes:
         - ./caddy:/etc/caddy:ro
         - ./caddy-data:/data
       networks:
         default:
           ipv4_address: 172.30.42.2
   ```

4. Start it with `docker compose down`, then `docker compose up -d`.

Caddy gets the certificate by itself, renews it, and sends `http://` visitors on to `https://`. Hatchdoor sees each visitor at their own address.

## nginx

1. Do [[#Get the address ready]] and [[#Give the proxy a fixed address]].
2. Make a folder `nginx` next to `compose.yaml`, with a file `nginx.conf` in it:

   ```nginx
   load_module modules/ngx_http_acme_module.so;

   events {}

   http {
       # Docker's own name server, to find the Hatchdoor container.
       resolver 127.0.0.11 valid=10s;

       acme_issuer letsencrypt {
           uri https://acme-v02.api.letsencrypt.org/directory;
           state_path /var/cache/nginx/acme;
           accept_terms_of_service;
       }

       server {
           listen 80;
           server_name notes.example.com;
           location / {
               return 301 https://$host$request_uri;
           }
       }

       server {
           listen 443 ssl;
           server_name notes.example.com;

           acme_certificate letsencrypt;
           ssl_certificate $acme_certificate;
           ssl_certificate_key $acme_certificate_key;
           ssl_certificate_cache max=2;

           # nginx refuses files over 1 MB unless told otherwise.
           client_max_body_size 50m;

           location / {
               set $hatchdoor http://hatchdoor:42824;
               proxy_pass $hatchdoor;
               proxy_buffering off;
               proxy_set_header Host $http_host;
               proxy_set_header X-Forwarded-For $remote_addr;
               proxy_set_header X-Forwarded-Proto $scheme;
               proxy_set_header X-Forwarded-Host $http_host;
           }
       }
   }
   ```

3. Add this to `compose.yaml`, under `services:` and beside `hatchdoor:`:

   ```yaml
     nginx:
       image: nginx:stable
       restart: unless-stopped
       ports:
         - "80:80"
         - "443:443"
       volumes:
         - ./nginx/nginx.conf:/etc/nginx/nginx.conf:ro
         - ./nginx-certificates:/var/cache/nginx/acme
       networks:
         default:
           ipv4_address: 172.30.42.2
   ```

4. Start it with `docker compose down`, then `docker compose up -d`.

nginx gets the certificate by itself and renews it. `accept_terms_of_service` means that you agree to the [terms of Let's Encrypt](https://letsencrypt.org/repository/), which gives it out. The first certificate can take a minute, and until then the browser cannot connect.

Hatchdoor sees each visitor at their own address. The lines with `X-Forwarded-For` and `X-Forwarded-Proto` tell it that address and that the visitor used HTTPS. Keep `$remote_addr` as it is here.

## Traefik

1. Do [[#Get the address ready]] and [[#Give the proxy a fixed address]].
2. Make a folder `traefik` next to `compose.yaml`, with a file `hatchdoor.yaml` in it:

   ```yaml
   http:
     routers:
       hatchdoor:
         rule: Host(`notes.example.com`)
         entryPoints:
           - websecure
         service: hatchdoor
         tls:
           certResolver: letsencrypt
     services:
       hatchdoor:
         loadBalancer:
           servers:
             - url: http://hatchdoor:42824
   ```

3. Add this to `compose.yaml`, under `services:` and beside `hatchdoor:`:

   ```yaml
     traefik:
       image: traefik:v3
       restart: unless-stopped
       command:
         - --entrypoints.web.address=:80
         - --entrypoints.web.http.redirections.entrypoint.to=websecure
         - --entrypoints.websecure.address=:443
         - --entrypoints.websecure.transport.respondingtimeouts.readtimeout=10m
         - --certificatesresolvers.letsencrypt.acme.tlschallenge=true
         - --certificatesresolvers.letsencrypt.acme.storage=/certificates/acme.json
         - --providers.file.filename=/etc/traefik/hatchdoor.yaml
       ports:
         - "80:80"
         - "443:443"
       volumes:
         - ./traefik:/etc/traefik:ro
         - ./traefik-certificates:/certificates
       networks:
         default:
           ipv4_address: 172.30.42.2
   ```

4. Start it with `docker compose down`, then `docker compose up -d`.

Traefik gets the certificate by itself and renews it. Hatchdoor sees each visitor at their own address. The line with `readtimeout` is for slow connections: without it Traefik cuts off every upload after a minute.

This recipe names Hatchdoor in a file and not with labels. For labels Traefik needs access to Docker itself, and whoever breaks into it then has the whole computer.

## Nginx Proxy Manager

1. Do [[#Get the address ready]] and [[#Give the proxy a fixed address]].
2. Add this to `compose.yaml`, under `services:` and beside `hatchdoor:`:

   ```yaml
     nginx-proxy-manager:
       image: jc21/nginx-proxy-manager:2
       restart: unless-stopped
       ports:
         - "80:80"
         - "443:443"
         - "81:81"
       volumes:
         - ./npm-data:/data
         - ./npm-certificates:/etc/letsencrypt
       networks:
         default:
           ipv4_address: 172.30.42.2
   ```

   Port 81 is the page where you set it up. Keep it on your home network: never forward it in your router.

3. Start it with `docker compose down`, then `docker compose up -d`.
4. Open `http://<address-of-the-computer>:81` and make your account there. Use an e-mail address of your own: it also goes to Let's Encrypt, which gives out the certificate and refuses an invented one.
5. Choose **Hosts** → **Proxy Hosts** → **Add Proxy Host**.
6. Fill in the **Details** tab: `notes.example.com` under **Domain Names**, `http` as the **Scheme**, `hatchdoor` as the **Forward Hostname / IP** and `42824` as the **Forward Port**.
7. On the **SSL** tab, choose **Request a new Certificate** and turn on **Force SSL**.
8. On the tab with the gear wheel, type these two lines:

   ```nginx
   proxy_buffering off;
   set_real_ip_from unix:;
   ```

9. Press **Save**. The certificate can take a minute.

Hatchdoor sees each visitor at their own address. Three settings here are easy to skip, and each matters:

- **Force SSL.** Nginx Proxy Manager passes on what a visitor claims about using HTTPS. With this switch on, the claim makes no difference.
- **`set_real_ip_from unix:;`** Without it, anyone on your home network can claim to come from any address.
- **`proxy_buffering off;`** Without it, an open page does not notice changes that are made elsewhere.

## Cloudflare Tunnel

1. Do [[#Give the proxy a fixed address]].
2. In the [Cloudflare dashboard](https://dash.cloudflare.com), go to **Networking** → **Tunnels** and choose **Create Tunnel**. Give it a name.
3. Cloudflare shows a command to install it. Copy only the long token at its end, and put it in a new file `tunnel.env`, next to `compose.yaml`:

   ```text
   TUNNEL_TOKEN=<the long token>
   ```

4. Add this to `compose.yaml`, under `services:` and beside `hatchdoor:`:

   ```yaml
     cloudflared:
       image: cloudflare/cloudflared:latest
       restart: unless-stopped
       command: tunnel --no-autoupdate run
       env_file:
         - tunnel.env
       networks:
         default:
           ipv4_address: 172.30.42.2
   ```

5. Start it with `docker compose down`, then `docker compose up -d`. Then wait until the Cloudflare page says that the tunnel is healthy.
6. Under **Routes**, choose **Add route** → **Published application**. Pick the name, such as `notes.example.com`, and enter `http://hatchdoor:42824` as the **Service URL**.
7. Turn on **Always Use HTTPS** for the domain, under **SSL/TLS** → **Edge Certificates**, so that somebody who types `http://` is sent on to `https://`.

Hatchdoor sees each visitor at their own address, which Cloudflare passes on.

Whoever has the token can run your tunnel, so treat `tunnel.env` like a password. It has a file of its own because everything in `.env` is passed to Hatchdoor too.

HTTPS ends at Cloudflare and begins again in the tunnel, so Cloudflare could read your notes and passwords on the way. With a proxy on your own computer nobody in between can.

## Tailscale

[Tailscale](https://tailscale.com) is a VPN: it joins your own devices into one private network, wherever they are. Its addresses count as home, so the plain address works over it with no proxy at all. Open port 42824 as in [[Install Hatchdoor with Docker Compose#Optional: expose Hatchdoor to your LAN]], and use `http://<tailscale-address-of-the-computer>:42824` on your other devices. Hatchdoor sees each device at its own Tailscale address.

Tailscale can also give Hatchdoor an `https://` address, which some agent apps insist on. Install Tailscale on the computer itself, not in a container.

1. Do step 1 of [[#Give the proxy a fixed address]].
2. Look at the `ports` line in `compose.yaml`. It has to say `"127.0.0.1:42824:42824"`, as in the install guide. Put `127.0.0.1:` back if you took it out. The plain `http://` address then stops working on your other devices, which use the `https://` one from now on.
3. Add this line to `.env`. Tailscale runs outside the containers, so Hatchdoor sees it at the address that the computer itself has on that network, the `gateway`:

   ```text
   HATCHDOOR_TRUSTED_PROXY=172.30.42.1
   ```

4. Run `docker compose down`, then `docker compose up -d`.
5. Run this on the same computer:

   ```bash
   sudo tailscale serve --bg 42824
   ```

   The first time, it gives you a link to allow HTTPS for your network, and you run the command again after that. It then prints your `https://` address, which works on all your devices that have Tailscale on.

> [!warning] Keep `127.0.0.1:` in front of the port
> At the `gateway` address Hatchdoor also sees every other program on the computer, and believes what it says about where a visitor comes from. With the port open to your home network, some of your visitors would arrive from that address too, and could pretend to be anyone.

### Open it to everyone with Funnel

Funnel is the part of Tailscale that opens the same address to the whole internet, also for people and agents without Tailscale. This was run on Linux. On a Mac, Funnel can need another version of Tailscale than the app: see [Tailscale's own page](https://tailscale.com/docs/features/tailscale-funnel).

1. Do all the steps above.
2. Run this on the same computer:

   ```bash
   sudo tailscale funnel --bg 42824
   ```

   The first time, it gives you a link to allow Funnel, and you run the command again after that. The address can take ten minutes to work everywhere.

Hatchdoor sees somebody without Tailscale at their own address, as a visitor from outside. Your own devices that have Tailscale on still count as home.

To close it again and keep the address for your own devices, run `sudo tailscale serve --bg 42824`. To close it for your own devices too, run `sudo tailscale serve --https=443 off`.

## Check that it works

1. Turn Wi-Fi off on your phone, so that you come in from outside, and open your `https://` address. Sign in.
2. Open **Settings** → **Security** and press the line about the connection. It says **Connections are encrypted** when all is well, and names your proxy when something is wrong. That opens **How people reach this server**.

**Where you come from** should show the address your phone has on the internet, followed by "from outside, over HTTPS. Your proxy reported this." To compare, search the web for "what is my IP" on the same phone. Many phones have two, a long one with colons in it (IPv6) and a short one with dots (IPv4). Either is right, as long as it is your phone's. **Trusted proxy** should show the address you put in `.env`.

On a phone with Tailscale on you are "at home" instead, also when you are not. Your address then starts with `100.` or `fd7a:`. To check Funnel, turn Tailscale off on the phone.

| What you see instead | What is wrong |
| --- | --- |
| "Hatchdoor won't sign you in here" | You opened the `http://` address, or the proxy sends no `X-Forwarded-Proto`. With **HTTPS only** on, it can also be that `HATCHDOOR_TRUSTED_PROXY` names the wrong address. |
| "That is a program in front of Hatchdoor, not your device." | No proxy is named, or a wrong one. With a recipe from this page, compare the address in `.env` with the one in `compose.yaml`. With a proxy of your own, read [[#With a proxy you already have]] before you name the address you see. |
| "Your proxy did not say." | The proxy sends no `X-Forwarded-For`. |
| An address such as `172.30.42.1`, "at home" | The proxy itself cannot see its visitors. This is how IPv6 visitors look, and everybody on some container set-ups: [[The security model#What Docker and Podman pass on]]. |

Agents use the same address with `/mcp` behind it, such as `https://notes.example.com/mcp`.

## A proxy that adds no HTTPS

A proxy or a tunnel can also hand on visitors who came over plain `http://`. What Hatchdoor makes of them depends on what it knows:

- **You named the proxy, and it says who the visitor is.** Hatchdoor sees their own address and that they used no HTTPS, and refuses them with a page that says why.
- **You did not name it, or it does not say who the visitor is.** Hatchdoor cannot see where they are, and takes them for somebody at home. It lets them sign in over plain HTTP, and their password crosses the internet where others can read it.

**HTTPS only** closes the second case. With it on, Hatchdoor refuses every request that it does not know to be HTTPS, from home too. Turn it on once the check above is right, in **Settings** → **Security** → **How people reach this server**, or with `HATCHDOOR_HTTPS_ONLY=true` in `.env`.

Two things change for you then. The plain address on your home network stops working, for people and agents, so everyone uses the `https://` one. And when that address breaks, you need the server to get back in: [[The security model#HTTPS]] says how, and names the one connection that still gets in without HTTPS.

## With a proxy you already have

1. Point it at Hatchdoor and name it, as [[Install Hatchdoor with Docker Compose#Behind a reverse proxy]] describes. That section says what to do for a proxy in a container, on the same computer and on another one, and has the lines your proxy needs.
2. Make sure that the proxy writes the visitor's address itself. One that passes on what the visitor sent lets them pretend to be anyone.
3. [[#Check that it works|Check it]].
