// Side-effect module, imported first in main.tsx: ES modules evaluate in import order, so
// window.islandAPI exists before any app module reads it, as Electron's preload guaranteed.
import { installTauriBridge } from './tauriBridge';

installTauriBridge();
