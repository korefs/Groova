// Workers static assets return the whole file even for a browser's seek request.
export async function videoResponse(request, asset) {
  if (asset.status !== 200) return asset;
  const headers = new Headers(asset.headers);
  headers.set('Accept-Ranges', 'bytes');
  const range = /^bytes=(\d*)-(\d*)$/i.exec(request.headers.get('Range'));
  const validator = request.headers.get('If-Range');
  if (request.method !== 'GET' || !range || (!range[1] && !range[2]) ||
      (validator && validator !== headers.get('ETag'))) {
    return new Response(asset.body, { headers });
  }

  // Stream the common bytes=0- request without buffering the MP4.
  const length = Number(headers.get('Content-Length'));
  const file = length && Number(range[1]) === 0 && !range[2] ? null : await asset.arrayBuffer();
  const size = file?.byteLength ?? length;
  const start = range[1] ? Number(range[1]) : Math.max(0, size - Number(range[2]));
  const end = range[1] && range[2] ? Math.min(Number(range[2]), size - 1) : size - 1;
  if (start > end) {
    return new Response(null, { status: 416, headers: { 'Content-Range': `bytes */${size}` } });
  }
  headers.set('Content-Range', `bytes ${start}-${end}/${size}`);
  headers.set('Content-Length', String(end - start + 1));
  return new Response(file ? new Uint8Array(file, start, end - start + 1) : asset.body, { status: 206, headers });
}
