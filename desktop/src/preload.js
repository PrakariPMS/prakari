const { contextBridge } = require('electron');

contextBridge.exposeInMainWorld('prakari', Object.freeze({}));
