import type { BuiltinPluginDefinition } from '../core/registry/types';
import { applicationPlugin } from './application';
import { calculatorPlugin } from './calculator';
import { clipboardPlugin } from './clipboard';
import { systemCommandsPlugin } from './system-commands';
import { webSearchPlugin } from './web-search';

export const BUILTIN_PLUGINS: BuiltinPluginDefinition[] = [
  applicationPlugin,
  calculatorPlugin,
  clipboardPlugin,
  systemCommandsPlugin,
  webSearchPlugin,
];
