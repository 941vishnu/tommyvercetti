const http = require('node:http');
const fs = require('node:fs');
const path = require('node:path');
const file = path.resolve(__dirname, '../outputs/mac-transfer-20261209-122825/CNF-Larp-Mac-audit.zip');
const route = '/s0hers1itaf3elz3iiagz5jkbfz6quwi34xlsv7i573/CNF-Larp-Mac-audit.zip';
const server = http.createServer((req, res) => {
  if (req.url !== route || !['GET', 'HEAD'].includes(req.method)) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, {
    'Content-Type': 'application/zip',
    'Content-Length': fs.statSync(file).size,
    'Content-Disposition': 'attachment; filename="CNF-Larp-Mac-audit.zip"',
  });
  if (req.method === 'HEAD') res.end();
  else fs.createReadStream(file).on('error', () => res.destroy()).pipe(res);
});
server.listen(8874, '192.168.0.47', () => console.log('Listening on Wi-Fi port 8874'));
setTimeout(() => server.close(), 7200000).unref();
