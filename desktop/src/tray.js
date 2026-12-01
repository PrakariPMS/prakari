const TRAY_TITLE = 'Prakari Server';
const TIME_SYNC_ON_LABEL = 'Time sync: On';
const TIME_SYNC_OFF_LABEL = 'Warning: Time sync is off on this server PC';
const TIME_SYNC_UNKNOWN_LABEL = 'Time sync: Unknown';
const TIME_SYNC_CHECKING_LABEL = 'Time sync: Checking...';

const NORMAL_ICON_DATA_URL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9hAAAAM0lEQVR4nGNgGJRAIWHBf2yYIs1EGUJIM15DiNWM05BRA6hgAMXRSKwheDUTMoQozXQHAHrA/ok8vFTiAAAAAElFTkSuQmCC';

const WARNING_ICON_DATA_URL =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAYAAAAf8/9hAAAAO0lEQVR4nGNgGJTgShnPf2yYbI1EG4SuEAaIMgCbTbgMwGrIMDWApJig2ACKo5EUV+A0gJBBBDUOCAAAJzk1EJAdnUAAAAAASUVORK5CYII=';

function statusLabelForTimeSync(timeSync) {
  if (!timeSync) {
    return TIME_SYNC_CHECKING_LABEL;
  }
  if (timeSync.synced === true) {
    return TIME_SYNC_ON_LABEL;
  }
  if (timeSync.synced === false) {
    return TIME_SYNC_OFF_LABEL;
  }
  return TIME_SYNC_UNKNOWN_LABEL;
}

function normalizeServerWarnings(warnings) {
  if (!Array.isArray(warnings)) {
    return [];
  }
  return warnings
    .filter((entry) => typeof entry === 'string')
    .map((entry) => entry.trim())
    .filter((entry) => entry.length > 0);
}

function formatServerWarningLabel(warning) {
  return /^warning\s*:/i.test(warning) ? warning : `Warning: ${warning}`;
}

function createServerTray({ Tray, Menu, nativeImage, onOpen, onQuit, initialTimeSync = null }) {
  const normalIcon = nativeImage.createFromDataURL(NORMAL_ICON_DATA_URL);
  const warningIcon = nativeImage.createFromDataURL(WARNING_ICON_DATA_URL);
  const tray = new Tray(normalIcon);

  let checked = initialTimeSync !== null;
  let timeSync = initialTimeSync ? { ...initialTimeSync } : null;
  let serverWarnings = [];
  let destroyed = false;
  let currentTooltip = TRAY_TITLE;
  let currentIconVariant = 'normal';
  let currentMenuLabels = [];

  function activeWarnings() {
    const warnings = [];
    if (timeSync && timeSync.synced === false && typeof timeSync.warning === 'string' && timeSync.warning.length > 0) {
      warnings.push(timeSync.warning);
    }
    for (const warning of serverWarnings) {
      warnings.push(warning);
    }
    return warnings;
  }

  function refresh() {
    if (destroyed) {
      return;
    }
    const warnings = activeWarnings();
    const iconVariant = warnings.length > 0 ? 'warning' : 'normal';
    const tooltip = warnings.length > 0 ? `${TRAY_TITLE} — ${warnings.join('; ')}` : TRAY_TITLE;

    const template = [
      {
        label: 'Open Prakari',
        click: () => {
          onOpen?.();
        },
      },
      { type: 'separator' },
      {
        label: statusLabelForTimeSync(timeSync),
        enabled: false,
      },
      ...serverWarnings.map((warning) => ({
        label: formatServerWarningLabel(warning),
        enabled: false,
      })),
      { type: 'separator' },
      {
        label: 'Quit Prakari',
        click: () => {
          onQuit?.();
        },
      },
    ];

    const menu = Menu.buildFromTemplate(template);
    tray.setImage(iconVariant === 'warning' ? warningIcon : normalIcon);
    tray.setToolTip(tooltip);
    tray.setContextMenu(menu);

    currentTooltip = tooltip;
    currentIconVariant = iconVariant;
    currentMenuLabels = Array.isArray(menu?.items)
      ? menu.items.filter((item) => typeof item.label === 'string' && item.label.length > 0).map((item) => item.label)
      : template.filter((item) => typeof item.label === 'string' && item.label.length > 0).map((item) => item.label);
  }

  function setTimeSync(nextTimeSync) {
    if (destroyed) {
      return;
    }
    checked = true;
    timeSync = nextTimeSync ? { ...nextTimeSync } : null;
    refresh();
  }

  function setServerWarnings(nextWarnings) {
    if (destroyed) {
      return;
    }
    serverWarnings = normalizeServerWarnings(nextWarnings);
    refresh();
  }

  function getTrayState() {
    const isDestroyed = destroyed || (typeof tray.isDestroyed === 'function' && tray.isDestroyed());
    return {
      checked,
      tooltip: currentTooltip,
      iconVariant: currentIconVariant,
      menuLabels: [...currentMenuLabels],
      timeSync: timeSync ? { ...timeSync } : null,
      serverWarnings: [...serverWarnings],
      warnings: activeWarnings(),
      destroyed: isDestroyed,
    };
  }

  function destroy() {
    if (destroyed) {
      return;
    }
    destroyed = true;
    tray.destroy();
  }

  refresh();

  return {
    destroy,
    getTrayState,
    setServerWarnings,
    setTimeSync,
  };
}

module.exports = {
  NORMAL_ICON_DATA_URL,
  TIME_SYNC_CHECKING_LABEL,
  TIME_SYNC_OFF_LABEL,
  TIME_SYNC_ON_LABEL,
  TIME_SYNC_UNKNOWN_LABEL,
  TRAY_TITLE,
  WARNING_ICON_DATA_URL,
  createServerTray,
};
