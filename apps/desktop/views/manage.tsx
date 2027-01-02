import { retainAppScrollbars } from '@/packages/components/ui/app-scrollbars';
import { createRoot } from 'react-dom/client';
import { ManageEmbed } from './manage/embed';
import { MANAGE_STYLES } from './manage/styles';
import type { ManageWebKitWindow } from './manage/types';

function buildBundledInterFontFaces(): string {
  const baseUrl = (window as ManageWebKitWindow).ghostexGpui?.manageDocsResourceBaseUrl;
  if (!baseUrl) {
    return '';
  }
  const faces: readonly [string, number, 'normal' | 'italic'][] = [
    ['inter-light.ttf', 300, 'normal'],
    ['inter-regular.ttf', 400, 'normal'],
    ['inter-medium.ttf', 500, 'normal'],
    ['inter-semibold.ttf', 600, 'normal'],
    ['inter-bold.ttf', 700, 'normal'],
    ['inter-italic.ttf', 400, 'italic'],
  ];
  const rules: string[] = [];
  for (const family of ['Inter', 'Inter Variable']) {
    for (const [file, weight, style] of faces) {
      const url = new URL(`.ghostex-app-assets/${file}`, baseUrl).toString();
      rules.push(
        `@font-face { font-family: "${family}"; src: url("${url}") format("truetype"); font-weight: ${weight}; font-style: ${style}; font-display: swap; }`
      );
    }
  }
  return rules.join('\n');
}

const styleElement = document.createElement('style');
styleElement.textContent = `${buildBundledInterFontFaces()}\n${MANAGE_STYLES}`;
document.head.append(styleElement);

createRoot(document.getElementById('root')!).render(<ManageEmbed />);

const releaseScrollbars = retainAppScrollbars();
window.addEventListener('pagehide', releaseScrollbars, { once: true });
