export function allowedUrl(address, rules) {
  let url;
  try { url = new URL(address); } catch { return true; }
  if (!['http:', 'https:'].includes(url.protocol)) return true;
  return rules.some(rule => {
    try {
      if (!rule.includes('://')) {
        const host = new URL('https://' + rule).hostname;
        return url.hostname === host || url.hostname.endsWith('.' + host);
      }
      const target = new URL(rule);
      if (url.origin !== target.origin) return false;
      const pathMatch = target.pathname.endsWith('/')
        ? url.pathname.startsWith(target.pathname)
        : url.pathname === target.pathname;
      return pathMatch && (!target.search || target.search === url.search);
    } catch { return false; }
  });
}
