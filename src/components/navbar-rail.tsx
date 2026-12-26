import { navbarLayout } from "@/components/navbar-layout";
import type { Route } from "@/types/router";
import { LayoutGroup, motion, useReducedMotion, type Transition } from "framer-motion";
import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { MOTION, nextTabIndex, resolveTransition } from "@/util/motion";
import valoUtilsIcon from "../../src-tauri/icons/icon.png";

type NavbarRailProps = {
  directRoutes: Route[];
  /** Present only while the user has asked for the Logs tab. */
  logsRoute?: Route;
  settingsRoute?: Route;
  selectedId: string;
  translate: (key: string) => string;
  onSelect: (id: string, modality?: "pointer" | "keyboard") => void;
  statusControl: ReactNode;
};

type RailRouteButtonProps = {
  route: Route;
  active: boolean;
  translate: (key: string) => string;
  indicatorTransition: Transition;
  buttonRef: (element: HTMLButtonElement | null) => void;
  onSelectPointer: (id: string) => void;
  onKeyDown: (event: KeyboardEvent<HTMLButtonElement>) => void;
};

/** Route button with a shadcn/ui Tooltip to its right (hover and keyboard focus). */
const RailRouteButton = ({
  route,
  active,
  translate,
  indicatorTransition,
  buttonRef,
  onSelectPointer,
  onKeyDown,
}: RailRouteButtonProps) => {
  const label = translate(route.title);
  return (
    <Tooltip>
      <TooltipTrigger asChild>
        <button
          ref={buttonRef}
          type="button"
          aria-label={label}
          aria-current={active ? "page" : undefined}
          data-tooltip={label}
          className={`${navbarLayout.railButton} ${active ? "text-(--accent-foreground)" : navbarLayout.railButtonInactive}`}
          onClick={() => onSelectPointer(route.id)}
          onKeyDown={onKeyDown}
        >
          {active && (
            <motion.span
              layoutId="rail-active-tile"
              aria-hidden="true"
              data-rail-active-pill=""
              transition={indicatorTransition}
              className="pointer-events-none absolute inset-0 rounded-[12px] bg-(--accent) shadow-[0_4px_16px_rgba(128,100,233,0.35)]"
            />
          )}
          <span className={`relative z-10 ${navbarLayout.railIcon}`} aria-hidden="true">
            {route.icon}
          </span>
        </button>
      </TooltipTrigger>
      <TooltipContent side="right" sideOffset={12} className={navbarLayout.tooltip}>
        {label}
      </TooltipContent>
    </Tooltip>
  );
};

export const NavbarRail = ({
  directRoutes,
  logsRoute,
  settingsRoute,
  selectedId,
  translate,
  onSelect,
  statusControl,
}: NavbarRailProps) => {
  const reducedMotion = useReducedMotion();
  const [instant, setInstant] = useState(false);
  const buttonRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const orderedRoutes = [
    ...directRoutes,
    ...(logsRoute ? [logsRoute] : []),
    ...(settingsRoute ? [settingsRoute] : []),
  ];
  const indicatorTransition = resolveTransition(MOTION.railIndicator, {
    reducedMotion,
    instant,
  });

  const handlePointerSelect = (id: string) => {
    setInstant(false);
    onSelect(id, "pointer");
  };

  const handleKeyDown = (index: number) => (event: KeyboardEvent<HTMLButtonElement>) => {
    const next = nextTabIndex(index, orderedRoutes.length, event.key, "vertical");
    if (next === null) return;
    event.preventDefault();
    const target = orderedRoutes[next];
    if (!target) return;
    setInstant(true);
    onSelect(target.id, "keyboard");
    buttonRefs.current.get(target.id)?.focus();
  };

  const setButtonRef = (id: string) => (element: HTMLButtonElement | null) => {
    if (element) buttonRefs.current.set(id, element);
    else buttonRefs.current.delete(id);
  };

  const renderRoute = (route: Route, index: number) => (
    <RailRouteButton
      key={route.id}
      route={route}
      active={route.id === selectedId}
      translate={translate}
      indicatorTransition={indicatorTransition}
      buttonRef={setButtonRef(route.id)}
      onSelectPointer={handlePointerSelect}
      onKeyDown={handleKeyDown(index)}
    />
  );

  const logsIndex = directRoutes.length;
  const settingsIndex = logsIndex + (logsRoute ? 1 : 0);

  return (
    <aside className={navbarLayout.rail} data-command-rail="compact">
      <div className={navbarLayout.dock} data-rail-dock="">
        <div className={navbarLayout.railMark} aria-label="ValoUtils">
          <img
            src={valoUtilsIcon}
            alt=""
            aria-hidden="true"
            data-brand-mark="valoutils-icon"
            className="h-8 w-8 object-contain"
          />
        </div>

        <LayoutGroup id="primary-rail">
          <nav className={navbarLayout.railNav} aria-label={translate("nav.primary")}>
            <div className={navbarLayout.railRoutes} data-rail-section="routes">
              {directRoutes.map((route, index) => renderRoute(route, index))}
            </div>

            <div className={navbarLayout.railBottom} data-rail-section="bottom">
              {logsRoute && renderRoute(logsRoute, logsIndex)}
              {settingsRoute && renderRoute(settingsRoute, settingsIndex)}
            </div>
          </nav>
        </LayoutGroup>

        <div className={navbarLayout.railStatus}>{statusControl}</div>
      </div>
    </aside>
  );
};
