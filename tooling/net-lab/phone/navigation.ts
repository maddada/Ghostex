/** One stack of screens in place of React Navigation: the same screens mount, get focus and unmount, without pictures. */

export type Route = { key: string; name: string; params: any };
let stack: Route[] = [];
const watching = new Set<() => void>();
let count = 0;

const made = (name: string, params?: any): Route => ({ key: `${name}-${++count}`, name, params });
function show(next: Route[]): void {
  stack = next;
  for (const changed of [...watching]) changed();
}
function go(name: string, params?: any): void {
  const at = stack.findIndex((route) => route.name === name);
  if (at < 0) show([...stack, made(name, params)]);
  else show([...stack.slice(0, at), { ...stack[at]!, params: { ...stack[at]!.params, ...params } }]);
}
const state = () => ({ index: stack.length - 1, key: 'stack', type: 'stack', routeNames: [], routes: stack });
const back = () => stack.length > 1 && show(stack.slice(0, -1));

/** What a screen gets as `navigation`, and what the app keeps as its container's ref. */
export const navigation: any = {
  navigate: (to: any, params?: any) => (typeof to === 'object' ? go(to.name, to.params) : go(to, params)),
  push: (name: string, params?: any) => show([...stack, made(name, params)]),
  replace: (name: string, params?: any) => show([...stack.slice(0, -1), made(name, params)]),
  popTo: go,
  goBack: back,
  pop: back,
  popToTop: () => show(stack.slice(0, 1)),
  canGoBack: () => stack.length > 1,
  reset: (next: any) => show(next.routes.map((route: any) => made(route.name, route.params))),
  dispatch(action: any) {
    const { type, payload } = typeof action === 'function' ? action(state()) : action;
    if (type === 'RESET') navigation.reset(payload);
    else if (type === 'PUSH' || type === 'REPLACE') navigation[type.toLowerCase()](payload.name, payload.params);
    else if (type === 'GO_BACK' || type === 'POP') back();
    else if (type === 'POP_TO_TOP') navigation.popToTop();
    else if (type === 'SET_PARAMS') navigation.setParams(payload.params);
    else go(payload.name, payload.params);
  },
  setParams: (params: any) => go(stack.at(-1)!.name, params),
  setOptions: () => undefined,
  isFocused: () => true,
  isReady: () => stack.length > 0,
  getState: state,
  getRootState: state,
  getParent: () => undefined,
  getId: () => undefined,
  getCurrentRoute: () => stack.at(-1),
  getCurrentOptions: () => ({}),
  addListener: () => () => undefined,
  removeListener: () => undefined,
};
navigation.current = navigation;

export function makeNavigation(React: any): { native: Record<string, unknown>; stack: Record<string, unknown> } {
  const Place = React.createContext(null);
  const Screen = () => null;
  const useStack = (): Route[] =>
    React.useSyncExternalStore(
      (changed: () => void) => (watching.add(changed), () => watching.delete(changed)),
      () => stack
    );
  const screensOf = (children: any): any[] =>
    React.Children.toArray(children).flatMap((child: any) =>
      child.type === Screen ? [child.props] : screensOf(child.props?.children ?? [])
    );
  const Navigator = ({ children }: any) => {
    const screens = screensOf(children);
    const shown = useStack();
    React.useEffect(() => {
      if (!stack.some((route) => screens.some((screen) => screen.name === route.name))) show([made(screens[0].name)]);
    });
    return shown.map((route, index) => {
      const screen = screens.find((one) => one.name === route.name);
      if (screen === undefined) return null;
      const props = { navigation, route };
      const content =
        screen.component !== undefined
          ? React.createElement(screen.component, props)
          : typeof screen.children === 'function'
            ? screen.children(props)
            : screen.children;
      return React.createElement(
        Place.Provider,
        { key: route.key, value: { route, focused: index === shown.length - 1 } },
        content
      );
    });
  };
  const useIsFocused = () => React.useContext(Place)?.focused ?? true;
  const action = (type: string) => (name: any, params: any) => ({
    type,
    payload: typeof name === 'object' ? name : { name, params },
  });
  const bare = (type: string) => () => ({ type });
  return {
    stack: { createNativeStackNavigator: () => ({ Navigator, Screen, Group: ({ children }: any) => children }) },
    native: {
      CommonActions: {
        navigate: action('NAVIGATE'),
        reset: action('RESET'),
        goBack: bare('GO_BACK'),
        setParams: (params: any) => ({ type: 'SET_PARAMS', payload: { params } }),
      },
      StackActions: {
        push: action('PUSH'),
        replace: action('REPLACE'),
        popTo: action('POP_TO'),
        pop: bare('POP'),
        popToTop: bare('POP_TO_TOP'),
      },
      DarkTheme: { dark: true, colors: {}, fonts: {} },
      DefaultTheme: { dark: false, colors: {}, fonts: {} },
      NavigationContext: Place,
      createNavigationContainerRef: () => navigation,
      NavigationContainer({ children, onReady, onStateChange }: any) {
        const shown = useStack();
        const ready = React.useRef(false);
        React.useEffect(() => {
          if (shown.length === 0) return;
          if (ready.current) onStateChange?.(state());
          else onReady?.();
          ready.current = true;
        }, [shown]);
        return children;
      },
      useNavigation: () => navigation,
      useNavigationState: (select: any) => (useStack(), select(state())),
      useRoute: () => React.useContext(Place)?.route,
      useIsFocused,
      useFocusEffect(effect: () => any) {
        const focused = useIsFocused();
        React.useEffect(() => (focused ? effect() : undefined), [effect, focused]);
      },
    },
  };
}
