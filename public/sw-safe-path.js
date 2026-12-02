/* Shared by public/sw.js — unit-tested via src/swSafeRelativePath.test.ts */
function safeRelativePath(raw) {
  if (typeof raw !== "string") return "/";
  const t = raw.trim();
  if (!t.startsWith("/") || t.startsWith("//") || t.includes("\\")) return "/";
  return t;
}

function sameOriginHref(path, origin) {
  let rel = safeRelativePath(path);
  if (rel === "/" && path !== "/") {
    rel = "/club-admin-map.html";
  }
  try {
    const u = new URL(rel, origin);
    if (u.origin !== origin) return new URL("/club-admin-map.html", origin).href;
    return u.href;
  } catch {
    return new URL("/club-admin-map.html", origin).href;
  }
}