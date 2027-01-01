/** React Native's Animated without pictures: values change and animations end, at the times they would. */

class Value {
  constructor(private value: any = 0) {}
  setValue(value: any): void {
    this.value = value;
  }
  setOffset(): void {}
  flattenOffset(): void {}
  extractOffset(): void {}
  addListener(): string {
    return '';
  }
  removeListener(): void {}
  removeAllListeners(): void {}
  stopAnimation(done?: (value: any) => void): void {
    done?.(this.value);
  }
  resetAnimation(done?: (value: any) => void): void {
    done?.(this.value);
  }
  interpolate(): Value {
    return new Value();
  }
  getLayout(): object {
    return {};
  }
  getTranslateTransform(): object[] {
    return [];
  }
}
class ValueXY extends Value {
  x = new Value();
  y = new Value();
}

type Animation = { start(done?: (end: { finished: boolean }) => void): void; stop(): void; reset(): void; ms: number };

function animation(ms: number, end: () => void = () => undefined): Animation {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let told: ((end: { finished: boolean }) => void) | undefined;
  const finish = (finished: boolean) => {
    clearTimeout(timer);
    timer = undefined;
    const tell = told;
    told = undefined;
    if (finished) end();
    tell?.({ finished });
  };
  return {
    ms,
    start(done) {
      told = done;
      if (ms !== Infinity) timer = setTimeout(() => finish(true), ms);
    },
    stop: () => finish(false),
    reset: () => finish(false),
  };
}
const to =
  (usual: number) =>
  (value: Value, { toValue, duration = usual, delay = 0 }: any) =>
    animation(duration + delay, () => value.setValue(toValue));

export const makeAnimated = (views: object) => ({
  ...views,
  Value,
  ValueXY,
  timing: to(500),
  spring: to(400),
  decay: () => animation(400),
  delay: (ms: number) => animation(ms),
  sequence: (all: Animation[]) => animation(all.reduce((sum, one) => sum + one.ms, 0)),
  parallel: (all: Animation[]) => animation(Math.max(0, ...all.map((one) => one.ms))),
  stagger: (ms: number, all: Animation[]) => animation(Math.max(0, ...all.map((one, at) => one.ms + ms * at))),
  loop: () => animation(Infinity),
  event: () => () => undefined,
  add: () => new Value(),
  subtract: () => new Value(),
  multiply: () => new Value(),
  divide: () => new Value(),
  diffClamp: () => new Value(),
  createAnimatedComponent: (component: unknown) => component,
});
