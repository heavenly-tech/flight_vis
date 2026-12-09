/**
 * Node 22.12 exposes an experimental global localStorage that is undefined
 * without --localstorage-file; Vitest/jsdom tests need a real Storage implementation.
 */
import { JSDOM } from "jsdom";

function needsPolyfill(): boolean {
  const ls = globalThis.localStorage;
  return typeof ls === "undefined" || typeof ls.getItem !== "function";
}

if (needsPolyfill()) {
  const dom = new JSDOM("<!doctype html><html><body></body></html>", {
    url: "http://localhost/",
  });
  Object.defineProperty(globalThis, "localStorage", {
    value: dom.window.localStorage,
    configurable: true,
  });
  Object.defineProperty(globalThis, "sessionStorage", {
    value: dom.window.sessionStorage,
    configurable: true,
  });
}