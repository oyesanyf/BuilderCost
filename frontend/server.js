'use strict';

const http = require('node:http');
const https = require('node:https');
const path = require('node:path');
const express = require('express');

const HOST = '127.0.0.1';
const PREFERRED_PORT = Number.parseInt(process.env.FRONTEND_PORT || process.env.PORT || '3000', 10);
const STRICT_PORT = process.env.STRICT_PORT === '1' || process.env.STRICT_PORT === 'true';
const BACKEND_URL = (process.env.BACKEND_URL || 'http://127.0.0.1:8000').replace(/\/+$/, '');
const PROXY_TIMEOUT_MS = Number.parseInt(process.env.PROXY_TIMEOUT_MS || '600000', 10);
const MAX_PORT_RETRIES = 100;
let activePort = PREFERRED_PORT;

const HOP_BY_HOP_HEADERS = new Set([
  'connection',
  'keep-alive',
  'proxy-authenticate',
  'proxy-authorization',
  'te',
  'trailers',
  'transfer-encoding',
  'upgrade',
  'host',
]);

function buildForwardHeaders(incomingHeaders, targetHost) {
  const headers = {};
  for (const [key, value] of Object.entries(incomingHeaders)) {
    const lower = key.toLowerCase();
    if (HOP_BY_HOP_HEADERS.has(lower) || value === undefined) {
      continue;
    }
    headers[key] = value;
  }
  headers.host = targetHost;
  return headers;
}

function apiProxyMiddleware(req, res) {
  let targetUrl;
  try {
    targetUrl = new URL(`${BACKEND_URL}/api${req.url}`);
  } catch {
    res.status(400).json({
      error: 'INVALID_PROXY_TARGET',
      message: 'Malformed proxy request path.',
    });
    return;
  }

  const transport = targetUrl.protocol === 'https:' ? https : http;
  const options = {
    protocol: targetUrl.protocol,
    hostname: targetUrl.hostname,
    port: targetUrl.port || (targetUrl.protocol === 'https:' ? 443 : 80),
    path: `${targetUrl.pathname}${targetUrl.search}`,
    method: req.method,
    headers: buildForwardHeaders(req.headers, targetUrl.host),
  };

  const proxyReq = transport.request(options, (proxyRes) => {
    const responseHeaders = {};
    for (const [key, value] of Object.entries(proxyRes.headers)) {
      if (!HOP_BY_HOP_HEADERS.has(key.toLowerCase()) && value !== undefined) {
        responseHeaders[key] = value;
      }
    }
    res.writeHead(proxyRes.statusCode || 502, responseHeaders);
    proxyRes.pipe(res);
  });

  proxyReq.setTimeout(PROXY_TIMEOUT_MS, () => {
    const err = new Error('Upstream backend request timed out');
    err.code = 'ETIMEDOUT';
    proxyReq.destroy(err);
  });

  proxyReq.on('error', (err) => {
    // Log only non-sensitive error metadata; never log bodies or API keys.
    console.error(`[proxy] ${req.method} /api error: ${err.code || err.message}`);
    if (!res.headersSent) {
      if (err.code === 'ETIMEDOUT') {
        res.status(504).json({
          error: 'BACKEND_TIMEOUT',
          message: 'Backend estimation request timed out while waiting for the model or pricing search. Please retry or choose a faster model.',
        });
      } else {
        res.status(502).json({
          error: 'BACKEND_UNAVAILABLE',
          message: `Unable to reach backend estimation service (${BACKEND_URL}).`,
        });
      }
    } else if (!res.writableEnded) {
      res.end();
    }
  });

  req.on('aborted', () => {
    proxyReq.destroy();
  });

  req.pipe(proxyReq);
}

const app = express();
app.disable('x-powered-by');

// Mount API proxy BEFORE any body parsing middleware so multipart boundaries and streams pass untouched.
app.use('/api', apiProxyMiddleware);

app.get('/healthz', (_req, res) => {
  res.json({
    status: 'ok',
    port: activePort,
    backend_url: BACKEND_URL,
  });
});

app.use(express.static(path.join(__dirname, 'public'), {
  etag: true,
  lastModified: true,
}));

const server = http.createServer(app);
server.requestTimeout = PROXY_TIMEOUT_MS;
server.headersTimeout = PROXY_TIMEOUT_MS + 5000;
server.keepAliveTimeout = 65000;

let portAttempt = 0;

function listenOnPort(portToTry) {
  server.listen(portToTry, HOST);
}

server.on('listening', () => {
  const addr = server.address();
  activePort = (addr && typeof addr === 'object') ? addr.port : PREFERRED_PORT;
  if (PREFERRED_PORT > 0 && activePort !== PREFERRED_PORT) {
    console.warn(`[BuilderCost UI] Preferred port ${PREFERRED_PORT} was busy; dynamically bound to port ${activePort}.`);
  }
  console.log(`BuilderCost Web UI listening at http://${HOST}:${activePort} (proxying /api -> ${BACKEND_URL}/api)`);
});

server.on('error', (err) => {
  if ((err.code === 'EADDRINUSE' || err.code === 'EACCES') && !STRICT_PORT) {
    portAttempt += 1;
    if (PREFERRED_PORT > 0 && portAttempt <= MAX_PORT_RETRIES && PREFERRED_PORT + portAttempt <= 65535) {
      const nextPort = PREFERRED_PORT + portAttempt;
      console.warn(`[BuilderCost UI] Port ${PREFERRED_PORT + portAttempt - 1} in use (${err.code}); trying ${nextPort}...`);
      listenOnPort(nextPort);
      return;
    }
    if (portAttempt === MAX_PORT_RETRIES + 1) {
      console.warn('[BuilderCost UI] Sequential ports occupied; requesting OS ephemeral port...');
      listenOnPort(0);
      return;
    }
  }
  console.error(`[BuilderCost UI] Failed to bind server: ${err.message}`);
  process.exit(1);
});

listenOnPort(Number.isFinite(PREFERRED_PORT) && PREFERRED_PORT >= 0 ? PREFERRED_PORT : 3000);
