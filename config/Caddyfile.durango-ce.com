# Caddyfile for durango-ce.com on the Durango-CE VM (43.134.94.253)
# Install Caddy (Ubuntu): sudo apt install -y caddy
# Copy to /etc/caddy/Caddyfile and reload: sudo systemctl reload caddy
# Ensure DNS A records for durango-ce.com, www.durango-ce.com, and wiki.durango-ce.com
# point to 43.134.94.253 (Cloudflare Free proxy recommended for edge caching).

www.durango-ce.com {
    redir https://durango-ce.com{uri} permanent
}

durango-ce.com {
    encode zstd gzip

    # Live Encyclopedia, Server Directory, CA & Operations endpoints -> local durango-server
    @backend path /wiki /wiki/* /directory /servers.json /status /notice /admin /admin/* /api/*
    handle @backend {
        reverse_proxy 127.0.0.1:8190
    }

    # Static website root (place your index.html / assets in /var/www/durango-ce)
    handle {
        root * /var/www/durango-ce
        try_files {path} /index.html
        file_server
    }
}

wiki.durango-ce.com {
    encode zstd gzip

    @root path /
    rewrite @root /wiki

    reverse_proxy 127.0.0.1:8190
}
