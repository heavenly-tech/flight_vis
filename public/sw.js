/* Service worker: distress Web Push for club ops. Same-origin only. */
function safeRelativePath(raw) {
  if (typeof raw !== "string") return "/";
  const t = raw.trim();
  if (!t.startsWith("/") || t.startsWith("//")) return "/";
  return t;
}

self.addEventListener("push", (event) => {
  let data = { title: "Alerta de auxilio", body: "", tag: "distress", url: "/club-admin-map.html" };
  try {
    if (event.data) {
      const parsed = event.data.json();
      if (parsed && typeof parsed === "object") {
        data = { ...data, ...parsed };
      }
    }
  } catch {
    /* use defaults */
  }
  const tag = typeof data.tag === "string" ? data.tag : "distress";
  const title = typeof data.title === "string" ? data.title : "Alerta de auxilio";
  const body = typeof data.body === "string" ? data.body : "";
  const url = safeRelativePath(data.url);
  event.waitUntil(
    self.registration.showNotification(title, {
      body,
      tag,
      renotify: true,
      requireInteraction: true,
      data: { url },
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const raw = event.notification.data && event.notification.data.url;
  const url = safeRelativePath(raw || "/club-admin-map.html");
  event.waitUntil(
    clients.matchAll({ type: "window", includeUncontrolled: true }).then((list) => {
      for (const client of list) {
        if ("focus" in client) {
          client.navigate(url);
          return client.focus();
        }
      }
      if (clients.openWindow) {
        return clients.openWindow(url);
      }
      return undefined;
    }),
  );
});