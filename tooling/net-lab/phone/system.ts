/**
 * The rest of what the app finds in `globalThis` (phone/environment.ts has the first part): its own packages' code, made
 * into one script by phone/bundle.ts, in the order React Native and then Expo put it there.
 */
import './environment';
import { ExpoFetchModule } from './requests';

const g = globalThis as any;
g.RN$Bridgeless = true;
// None of the native modules these scripts look for at the start is here; without one, React Native's switches are at their defaults.
g.nativeModuleProxy = {};
g.__turboModuleProxy = () => null;
// expo/src/winter/fetch asks for its native module when it loads.
g.__netlabFetch = ExpoFetchModule;
Object.assign(g, require(process.env.NETLAB_SYSTEM!));
