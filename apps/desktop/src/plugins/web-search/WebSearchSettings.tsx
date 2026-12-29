import { useState, type FormEvent } from 'react';
import { Plus, RotateCcw, Trash2 } from 'lucide-react';
import type { BuiltinPluginSettingsProps } from '../../core/registry/types';
import {
  DEFAULT_SEARCH_ENGINES,
  getConfiguredEngines,
  type WebSearchEngine,
} from './index';

export function WebSearchSettings({
  language,
  pluginState,
  onUpdatePluginState,
  showToast,
}: BuiltinPluginSettingsProps) {
  const isZh = language === 'zh-CN';
  const [engKeyword, setEngKeyword] = useState('');
  const [engName, setEngName] = useState('');
  const [engUrl, setEngUrl] = useState('');

  const engines = getConfiguredEngines(pluginState.config);

  const saveEngines = async (next: WebSearchEngine[]) => {
    await onUpdatePluginState({
      ...pluginState,
      config: { ...pluginState.config, engines: next },
    });
    showToast(isZh ? '已保存' : 'Saved');
  };

  return (
    <div className="plugin-own-settings">
      <div className="plugin-settings-bar">
        <span className="muted-text">
          {isZh ? '输入「前缀 + 空格 + 关键词」触发' : 'Type "<prefix> <query>" to search'}
        </span>
        <button
          type="button"
          className="btn-secondary btn-sm"
          onClick={() => void saveEngines(DEFAULT_SEARCH_ENGINES)}
        >
          <RotateCcw size={12} />
          <span>{isZh ? '恢复默认' : 'Reset'}</span>
        </button>
      </div>

      <div className="settings-group">
        {engines.map((eng) => (
          <div key={eng.id} className="group-row">
            <div className="group-row-info">
              <div className="engine-row-title">
                <kbd className="kbd-pill">{eng.keyword}</kbd>
                <span className="setting-label">{eng.name}</span>
              </div>
              <div className="mono-text muted-text">{eng.urlTemplate}</div>
            </div>
            <button
              type="button"
              className="btn-icon danger row-reveal-action"
              aria-label={isZh ? '删除' : 'Delete'}
              onClick={() => void saveEngines(engines.filter((x) => x.id !== eng.id))}
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))}
      </div>

      <details className="xs-disclosure">
        <summary>{isZh ? '添加搜索引擎' : 'Add Search Engine'}</summary>
        <form
          className="xs-disclosure-body"
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            if (!engKeyword.trim() || !engName.trim() || !engUrl.includes('{query}')) {
              showToast(
                isZh
                  ? '请填写前缀、名称及含 {query} 的地址'
                  : 'Prefix, name, and URL with {query} required',
              );
              return;
            }
            const next: WebSearchEngine[] = [
              ...engines,
              {
                id: `custom_${Date.now()}`,
                keyword: engKeyword.trim().toLowerCase(),
                name: engName.trim(),
                urlTemplate: engUrl.trim(),
              },
            ];
            setEngKeyword('');
            setEngName('');
            setEngUrl('');
            void saveEngines(next);
          }}
        >
          <div className="manual-form-grid">
            <input
              type="text"
              className="text-input"
              aria-label={isZh ? '前缀' : 'Prefix'}
              value={engKeyword}
              placeholder={isZh ? '前缀（如 npm）' : 'Prefix (e.g. npm)'}
              onChange={(e) => setEngKeyword(e.target.value)}
            />
            <input
              type="text"
              className="text-input"
              aria-label={isZh ? '名称' : 'Name'}
              value={engName}
              placeholder={isZh ? '名称' : 'Name'}
              onChange={(e) => setEngName(e.target.value)}
            />
            <input
              type="url"
              className="text-input span-2"
              aria-label={isZh ? '搜索地址模板' : 'Search URL template'}
              value={engUrl}
              placeholder="https://www.npmjs.com/search?q={query}"
              onChange={(e) => setEngUrl(e.target.value)}
            />
          </div>
          <div className="form-footer-right">
            <button type="submit" className="btn-primary btn-sm">
              <Plus size={13} />
              <span>{isZh ? '添加' : 'Add'}</span>
            </button>
          </div>
        </form>
      </details>
    </div>
  );
}
