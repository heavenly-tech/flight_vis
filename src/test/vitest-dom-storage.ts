/**
 * Node 22+ can expose an experimental global `localStorage` without working
 * Storage methods, which shadows jsdom's implementation during vitest runs.
 */
import { JSDOM } from "jsdom";

function storageBroken(): boolean {
  const ls = globalThis.localStorage as Storage | undefined;
  return (
    typeof ls !== "undefined" &&
    (ls === null || typeof ls.getItem !== "function")
  );
}

if (storageBroken()) {
  const { localStorage, sessionStorage } = new JSDOM(
    "<!doctype html><html><body></body></html>",
  ).window;
  Object.defineProperty(globalThis, "localStorage", {
    value: localStorage,
    configurable: true,
    writable: true,
  });
  Object.defineProperty(globalThis, "sessionStorage", {
    value: sessionStorage,
    configurable: true,
    writable: true,
  });
}