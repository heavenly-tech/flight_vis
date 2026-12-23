import type { AdminRouteId } from "./adminRoutes";

export type AdminViewHtml = {
  mainHtml: string;
  dialogsHtml: string;
  titleKey: string;
  dataPage?: string;
};

const VIEWS: Record<AdminRouteId, AdminViewHtml> = {
  types: {
    titleKey: "nav.types",
    dataPage: "admin-types",
    dialogsHtml: "",
    mainHtml: `
      <h1 data-i18n="admin.types.title">Tipos de aeronave</h1>
      <p id="who" class="muted"></p>
      <form id="form" class="admin-form-row">
        <div class="field">
          <label for="code" data-i18n="admin.types.codeLabel">Código del tipo</label>
          <input id="code" data-i18n-placeholder="admin.types.codePlaceholder" placeholder="ej. C152" required />
        </div>
        <button type="submit" class="btn-primary" data-i18n="admin.types.save">Guardar tipo</button>
      </form>
      <p id="types-status" role="status" aria-live="polite" hidden></p>
      <ul id="list" class="admin-list"></ul>
    `,
  },
  tails: {
    titleKey: "nav.tails",
    dataPage: "admin-tails",
    dialogsHtml: "",
    mainHtml: `
      <h1 data-i18n="nav.tails">Matrículas</h1>
      <form id="form" class="admin-form-row">
        <div class="field">
          <label for="tail-input" data-i18n="admin.tails.tailLabel">Matrícula</label>
          <input id="tail-input" name="tail" data-i18n-placeholder="admin.tails.tailPlaceholder" placeholder="ej. CC-ABC" required />
        </div>
        <div class="field">
          <label for="type-input" data-i18n="admin.tails.typeLabel">Tipo de aeronave</label>
          <select id="type-input" name="type" required></select>
        </div>
        <button type="submit" class="btn-primary" data-i18n="admin.tails.save">Guardar matrícula</button>
      </form>
      <p id="tails-no-types-hint" class="muted" hidden></p>
      <p id="tails-status" role="status" aria-live="polite" hidden></p>
      <ul id="list" class="admin-list"></ul>
    `,
  },
  pilots: {
    titleKey: "nav.pilots",
    dataPage: "admin-pilots",
    mainHtml: `
      <h1 data-i18n="nav.pilots">Pilotos</h1>
      <section id="invite-section">
        <h2 class="fv-section-title" data-i18n="club.admin.inviteTitle">Invitar al club</h2>
        <p class="fv-section-lead" data-i18n="club.admin.inviteClubLead">
          Envía un correo de invitación para sumar un piloto o administrador al club.
        </p>
        <form id="invite-form" method="post" action="/api/admin/memberships/invite">
          <div class="field">
            <label for="invite-email" data-i18n="club.login.email">Correo</label>
            <input id="invite-email" type="email" required autocomplete="email" data-i18n-placeholder="club.login.email" />
          </div>
          <div class="field">
            <label for="invite-role" data-i18n="club.admin.inviteRoleLabel">Rol</label>
            <select id="invite-role" name="role">
              <option value="pilot" selected data-i18n="club.admin.rolePilot">Piloto</option>
              <option value="admin" data-i18n="club.admin.roleAdmin">Administrador</option>
            </select>
          </div>
          <button type="submit" class="btn-primary" data-i18n="club.admin.inviteSubmit">Enviar invitación</button>
        </form>
        <p id="invite-status" role="status" aria-live="polite"></p>
      </section>
      <p id="pending-pilots-notice" class="admin-notice" hidden></p>
      <h2 class="fv-section-title" data-i18n="club.admin.membershipsHeading">Membresías</h2>
      <p id="memberships-status" role="status" aria-live="polite" hidden></p>
      <div id="memberships" class="admin-list"></div>
    `,
    dialogsHtml: `
      <dialog id="remove-dialog" data-admin-dialog aria-labelledby="remove-dialog-title">
        <h2 id="remove-dialog-title" data-i18n="club.admin.removeConfirmTitle">Quitar acceso</h2>
        <p id="remove-dialog-body"></p>
        <div class="dialog-actions">
          <button type="button" id="remove-cancel" class="chip" data-i18n="common.cancel">Cancelar</button>
          <button type="button" id="remove-confirm" class="chip danger" data-i18n="club.admin.remove">Quitar acceso</button>
        </div>
      </dialog>
    `,
  },
  requests: {
    titleKey: "nav.requests",
    dataPage: "admin-requests",
    mainHtml: `
      <h1><span data-i18n="admin.requests.title">Solicitudes de acceso</span> <span id="badge" class="badge" hidden>0</span></h1>
      <p id="requests-status" role="status" aria-live="polite" hidden></p>
      <section id="pending-pilots-section">
        <h2 class="fv-section-title" data-i18n="admin.requests.pendingPilotsTitle">Pilotos pendientes de aprobación</h2>
        <ul id="pending-pilots" class="admin-list"></ul>
      </section>
      <section id="access-requests-section">
        <h2 class="fv-section-title" data-i18n="admin.requests.accessRequestsTitle">Solicitudes de habilitación</h2>
        <div id="list"></div>
      </section>
    `,
    dialogsHtml: `
      <dialog id="reject-dialog" data-admin-dialog aria-labelledby="reject-dialog-title">
        <form id="reject-form">
          <h2 id="reject-dialog-title" data-i18n="admin.requests.rejectTitle">Rechazar solicitud</h2>
          <p id="reject-dialog-summary"></p>
          <label class="dialog-field" for="reject-reason">
            <span data-i18n="admin.rejectPrompt">Motivo para el piloto</span>
            <textarea id="reject-reason" name="reason" rows="3" data-i18n-placeholder="admin.requests.rejectPlaceholder" placeholder="Escribe el motivo (opcional)"></textarea>
          </label>
          <div class="dialog-actions">
            <button type="button" id="reject-cancel" class="chip" data-i18n="common.cancel">Cancelar</button>
            <button type="submit" id="reject-confirm" class="chip danger" data-i18n="admin.reject">Rechazar</button>
          </div>
        </form>
      </dialog>
    `,
  },
  checkouts: {
    titleKey: "nav.checkouts",
    dataPage: "admin-checkouts",
    mainHtml: `
      <h1 data-i18n="nav.checkouts">Habilitaciones</h1>
      <form id="form" class="admin-form-grid">
        <div class="field">
          <label for="pilot" data-i18n="admin.checkouts.pilotLabel">Piloto</label>
          <select id="pilot" name="pilot_id" required></select>
        </div>
        <div class="field">
          <label for="type" data-i18n="admin.checkouts.typeLabel">Tipo de aeronave</label>
          <select id="type" name="type" required></select>
        </div>
        <div class="field">
          <label for="tail" data-i18n="admin.checkouts.tailLabel">Matrícula específica (opcional)</label>
          <select id="tail" name="tail"></select>
        </div>
        <div class="field">
          <label for="expires_at" data-i18n="admin.checkouts.expiresLabel">Vence (opcional)</label>
          <input id="expires_at" name="expires_at" type="date" />
        </div>
        <p id="pending-pilot-warning" class="admin-warning admin-form-full" role="alert" hidden></p>
        <button type="submit" class="btn-primary" data-i18n="admin.checkouts.add">Agregar habilitación</button>
      </form>
      <p id="checkouts-status" role="status" aria-live="polite" hidden></p>
      <ul id="list"></ul>
    `,
    dialogsHtml: `
      <dialog id="revoke-dialog" data-admin-dialog aria-labelledby="revoke-dialog-title">
        <h2 id="revoke-dialog-title" data-i18n="admin.checkouts.revokeTitle">Revocar habilitación</h2>
        <p id="revoke-dialog-body"></p>
        <div class="dialog-actions">
          <button type="button" id="revoke-cancel" class="chip" data-i18n="common.cancel">Cancelar</button>
          <button type="button" id="revoke-confirm" class="chip danger" data-i18n="admin.checkouts.revoke">Revocar</button>
        </div>
      </dialog>
    `,
  },
  map: {
    titleKey: "admin.clubHubMapTitle",
    mainHtml: `
      <h1 data-i18n="admin.clubHubMapTitle"></h1>
      <p class="muted" data-i18n="admin.tailFilterHint"></p>
      <section id="live-map-section">
        <div class="admin-map-header">
          <h2 class="section-heading" data-i18n="admin.liveAircraft"></h2>
          <span id="admin-base-badge" class="admin-base-badge" hidden></span>
        </div>
        <div class="admin-map-stage">
          <div id="admin-map" class="admin-map-canvas" data-testid="admin-map" role="region" data-i18n-aria="kiosk.liveMapAria"></div>
        </div>
        <p id="live-empty" class="muted live-empty" role="status" aria-live="polite" data-i18n="adminMap.noLiveAircraft" hidden></p>
        <ul id="live" class="live-list"></ul>
      </section>
      <section id="tail-filter-section">
        <h2 class="section-heading" data-i18n="admin.showTails"></h2>
        <div id="ticks"></div>
        <div class="btn-row">
          <button type="button" id="btn-tails-all" class="btn-secondary" data-i18n="adminMap.selectAllTails"></button>
          <button type="button" id="btn-tails-none" class="btn-secondary" data-i18n="adminMap.selectNoTails"></button>
          <button type="button" id="save" class="btn-primary" data-i18n="admin.saveSelection"></button>
        </div>
        <p id="tails-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
    `,
    dialogsHtml: "",
  },
  settings: {
    titleKey: "admin.settingsTitle",
    mainHtml: `
      <h1 data-i18n="admin.settingsTitle"></h1>
      <p class="muted" data-i18n="admin.settingsLead"></p>
      <section id="club-locale">
        <div class="field">
          <label for="club-locale-select" data-i18n="admin.clubDefaultLanguage"></label>
          <select id="club-locale-select"></select>
        </div>
        <p id="club-locale-help" class="muted" data-i18n="admin.clubDefaultLanguageHelp"></p>
        <button type="button" id="club-locale-save" class="btn-primary" data-i18n="common.save"></button>
        <p id="club-locale-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
      <section id="club-slug">
        <div class="field">
          <label for="club-slug-input" data-i18n="admin.clubSlug"></label>
          <input id="club-slug-input" type="text" maxlength="48" spellcheck="false" pattern="[a-z0-9-]+" />
        </div>
        <p id="club-slug-help" class="muted" data-i18n="admin.clubSlugHelp"></p>
        <button type="button" id="club-slug-save" class="btn-primary" data-i18n="admin.clubSlugSave"></button>
        <p id="club-slug-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
      <section id="club-base">
        <h2 class="section-heading" data-i18n="admin.aerodromeBase"></h2>
        <div class="admin-form-row">
          <div class="field">
            <label for="club-base-icao-input" data-i18n="admin.icaoCode"></label>
            <input id="club-base-icao-input" type="text" maxlength="4" spellcheck="false" />
          </div>
          <div class="field">
            <label for="club-base-lat-input" data-i18n="admin.latitude"></label>
            <input id="club-base-lat-input" type="number" step="0.0001" min="-90" max="90" />
          </div>
          <div class="field">
            <label for="club-base-lon-input" data-i18n="admin.longitude"></label>
            <input id="club-base-lon-input" type="number" step="0.0001" min="-180" max="180" />
          </div>
        </div>
        <button type="button" id="club-base-save" class="btn-primary" data-i18n="admin.saveBase"></button>
        <p id="club-base-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
      <section id="club-trail">
        <h2 class="section-heading" data-i18n="admin.trailTitle"></h2>
        <p id="club-trail-help" class="muted" data-i18n="admin.trailHelp"></p>
        <div id="club-trail-chips" class="trail-chip-row" role="group" data-i18n-aria="admin.trailTitle" data-testid="club-trail-chips"></div>
        <p id="club-trail-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
      <section id="club-nearby-public">
        <h2 class="section-heading" data-i18n="admin.nearbyPublicTitle"></h2>
        <p id="club-nearby-public-help" class="muted" data-i18n="admin.nearbyPublicHelp"></p>
        <div class="nearby-public-controls">
          <label class="nearby-public-toggle-label" for="club-nearby-public-toggle">
            <input id="club-nearby-public-toggle" type="checkbox" data-testid="club-nearby-public-toggle" />
            <span data-i18n="admin.nearbyPublicToggle"></span>
          </label>
          <div class="field nearby-public-radius-field">
            <label for="club-nearby-public-radius" data-i18n="admin.nearbyPublicRadius"></label>
            <select id="club-nearby-public-radius" data-testid="club-nearby-public-radius">
              <option value="10">10 km</option>
              <option value="25">25 km</option>
              <option value="50" selected>50 km</option>
              <option value="100">100 km</option>
              <option value="200">200 km</option>
            </select>
          </div>
        </div>
        <p id="club-nearby-public-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
      <section id="club-danger-zone" class="danger-zone" hidden>
        <h2 class="section-heading danger-zone-heading" data-i18n="adminMap.deleteClubTitle"></h2>
        <p class="danger-zone-warning" data-i18n="adminMap.deleteClubWarning"></p>
        <div class="field">
          <label for="club-delete-slug-input">
            <span data-i18n="adminMap.deleteClubConfirmLabel"></span>
            <code id="club-delete-slug-expected" class="danger-zone-slug-code"></code>
          </label>
          <input id="club-delete-slug-input" type="text" maxlength="48" autocomplete="off" spellcheck="false" />
        </div>
        <button type="button" id="club-delete-confirm" class="btn-danger" data-i18n="adminMap.deleteClubButton" disabled></button>
        <p id="club-delete-msg" class="error-msg" role="alert" aria-live="assertive"></p>
      </section>
    `,
    dialogsHtml: "",
  },
  kiosk: {
    titleKey: "admin.kioskAdminTitle",
    mainHtml: `
      <h1 data-i18n="admin.kioskAdminTitle"></h1>
      <p class="muted" data-i18n="admin.kioskAdminLead"></p>
      <section id="kiosk-layout-editor-section" class="admin-kiosk-card">
        <h2 class="section-heading" data-i18n="nav.kioskQr"></h2>
        <p class="muted" data-i18n="admin.kioskLayoutEditorLead"></p>
        <a class="btn-primary" id="kiosk-layout-editor-link" href="/club-screen.html?layoutEdit=1" data-i18n="admin.kioskLayoutEditorOpen"></a>
      </section>
      <section id="kiosk-checkin-visible-section" class="admin-kiosk-card">
        <h2 class="section-heading" data-i18n="admin.kioskScreenQrTitle"></h2>
        <p class="muted" data-i18n="admin.kioskScreenQrLead"></p>
        <label class="nearby-public-toggle-label" for="kiosk-checkin-visible-toggle">
          <input id="kiosk-checkin-visible-toggle" type="checkbox" data-testid="kiosk-checkin-visible-toggle" />
          <span data-i18n="admin.kioskCheckinQrVisible"></span>
        </label>
        <button type="button" id="kiosk-checkin-visible-save" class="btn-primary" data-i18n="admin.kioskCheckinQrVisibleSave"></button>
        <p id="kiosk-checkin-visible-msg" class="status-msg" role="status" aria-live="polite"></p>
      </section>
      <section id="kiosk-phone-qr-section" class="admin-kiosk-card">
        <h2 class="section-heading" data-i18n="admin.checkinQrTitle"></h2>
        <p class="muted" data-i18n="admin.checkinQrLead"></p>
        <div class="toolbar">
          <button type="button" id="btn-show-qr" class="btn-primary" data-i18n="admin.checkinQrShow" disabled></button>
          <button type="button" id="btn-hide-qr" class="btn-secondary" data-i18n="admin.checkinQrHide" hidden></button>
        </div>
        <div id="qr-panel" hidden>
          <img id="qr-img" alt="Código QR de registro" data-i18n-alt="kiosk.qrAlt" width="280" height="280" />
        </div>
        <p id="status" class="status-msg" role="status" aria-live="polite"></p>
      </section>
    `,
    dialogsHtml: "",
  },
};

export function adminViewHtml(routeId: AdminRouteId): AdminViewHtml {
  return VIEWS[routeId];
}
