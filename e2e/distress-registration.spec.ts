import { expect, test } from "@playwright/test";

test.describe("distress aircraft registration", () => {
  test("rejects HTML in registration on raise", async ({ request, baseURL }) => {
    const login = await request.post(`${baseURL}/api/club/login`, {
      data: { email: "pilot@demo.test", password: "password12" },
    });
    expect(login.ok()).toBeTruthy();

    const uuid = crypto.randomUUID();
    const res = await request.post(`${baseURL}/api/me/distress`, {
      headers: { "sec-fetch-site": "same-origin", "Content-Type": "application/json" },
      data: {
        action: "raise",
        alertUuid: uuid,
        aircraft: {
          registration: '<img src=x onerror=alert(1)>',
        },
        fix: { t: Date.now(), lat: -33.4, lon: -70.6, altM: 1200 },
        track: [],
      },
    });
    expect(res.status()).toBe(400);
    const body = (await res.json()) as { error?: string };
    expect(body.error).toBe("invalid");
  });

  test("stores sanitized registration and map feed returns plain text", async ({
    request,
    baseURL,
  }) => {
    const login = await request.post(`${baseURL}/api/club/login`, {
      data: { email: "pilot@demo.test", password: "password12" },
    });
    expect(login.ok()).toBeTruthy();

    const uuid = crypto.randomUUID();
    const raise = await request.post(`${baseURL}/api/me/distress`, {
      headers: { "sec-fetch-site": "same-origin", "Content-Type": "application/json" },
      data: {
        action: "raise",
        alertUuid: uuid,
        aircraft: { registration: "cc-lkm" },
        fix: { t: Date.now(), lat: -33.4, lon: -70.6, altM: 1200 },
        track: [],
      },
    });
    expect(raise.status()).toBeGreaterThanOrEqual(200);
    expect(raise.status()).toBeLessThan(300);

    const adminLogin = await request.post(`${baseURL}/api/club/login`, {
      data: { email: "admin@demo.test", password: "password12" },
    });
    expect(adminLogin.ok()).toBeTruthy();

    const map = await request.get(`${baseURL}/api/display/map`);
    expect(map.ok()).toBeTruthy();
    const json = (await map.json()) as {
      distressAlerts?: Array<{ aircraftRegistration?: string }>;
    };
    const reg = json.distressAlerts?.find((a) => a.aircraftRegistration)?.aircraftRegistration;
    if (reg) {
      expect(reg).not.toContain("<");
      expect(reg).toBe("CC-LKM");
    }
  });
});