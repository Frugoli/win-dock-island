import React from 'react';
import { DynamicIsland } from './components/DynamicIsland';
import { SidePanel } from './components/SidePanel';
import { useIslandTelemetry } from './hooks/useIslandTelemetry';

export const App: React.FC = () => {
  const {
    snapshot,
    settings,
    displays,
    isDesktopApp,
    isRefreshing,
    refreshNow,
    updateSettings,
    installHooks,
    accountCommand,
  } = useIslandTelemetry();

  const isSidePanel = settings.displayMode === 'side-panel';

  // In a regular browser (npm run dev:web), show a subtle Windows 11 dark backdrop so the shell is easy to inspect
  const wrapperClass = isDesktopApp
    ? 'w-full h-full bg-transparent'
    : isSidePanel
      ? 'w-screen h-screen bg-gradient-to-br from-[#0e1526] via-[#131829] to-[#0b0e18] overflow-hidden'
      : 'w-screen h-screen bg-gradient-to-br from-[#0e1526] via-[#131829] to-[#0b0e18] pt-3';

  return (
    <div className={wrapperClass}>
      {isSidePanel ? (
        <SidePanel
          snapshot={snapshot}
          settings={settings}
          displays={displays}
          isDesktopApp={isDesktopApp}
          isRefreshing={isRefreshing}
          onRefresh={refreshNow}
          onUpdateSettings={updateSettings}
          onInstallHooks={installHooks}
          onAccountCommand={accountCommand}
        />
      ) : (
        <DynamicIsland
          snapshot={snapshot}
          settings={settings}
          displays={displays}
          isDesktopApp={isDesktopApp}
          isRefreshing={isRefreshing}
          onRefresh={refreshNow}
          onUpdateSettings={updateSettings}
          onInstallHooks={installHooks}
          onAccountCommand={accountCommand}
        />
      )}
    </div>
  );
};

export default App;
