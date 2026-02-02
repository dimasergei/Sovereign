import React, { useState, useEffect, useRef } from 'react';
import { invoke } from '@tauri-apps/api/tauri';
import {
    BarChart3,
    ShieldAlert,
    BrainCircuit,
    Activity,
    TrendingUp,
    TrendingDown,
    Search,
    LayoutDashboard,
    Settings,
    RefreshCcw,
    Zap,
    AlertTriangle,
    Lock
} from 'lucide-react';
// Import CandlestickSeries for v5 compatibility
import { createChart, ColorType, IChartApi, CandlestickSeries } from 'lightweight-charts';
import {
    ResponsiveContainer,
    AreaChart,
    Area,
    XAxis,
    YAxis,
    CartesianGrid,
    Tooltip
} from 'recharts';

// Types
interface IntelData {
    news_summary: string;
    sentiment_summary: string;
    fundamentals_summary: string;
    technical_summary: string;
    bull_arg: string;
    bear_arg: string;
    verdict: string;
    bias: number;
    confidence: number;
}

interface AccountData {
    equity: number;
    pnl: number;
    pnl_pct: number;
    buying_power: number;
    exposure: number;
}

interface RiskData {
    daily_drawdown_pct: number;
    total_drawdown_pct: number;
    max_drawdown_limit: number;
    daily_loss_limit: number;
    current_exposure_pct: number;
    exposure_limit: number;
    open_positions: number;
    max_positions: number;
    safety_status: string;
}

interface ChartPoint {
    time: number;
    open: number;
    high: number;
    low: number;
    close: number;
}

interface ConfigSummary {
    symbols: string[];
    broker_type: string;
    paper: boolean;
    risk_max_pos: number;
    risk_max_daily_dd: number;
    config_path: string;
}

const App: React.FC = () => {
    const [activeTab, setActiveTab] = useState('dashboard');
    const [symbol, setSymbol] = useState('NVDA');
    const [loading, setLoading] = useState(false);
    const [intel, setIntel] = useState<IntelData | null>(null);
    const [account, setAccount] = useState<AccountData>({
        equity: 0,
        pnl: 0,
        pnl_pct: 0,
        buying_power: 0,
        exposure: 0
    });
    const [risk, setRisk] = useState<RiskData | null>(null);
    const [config, setConfig] = useState<ConfigSummary | null>(null);
    const [twsError, setTwsError] = useState<string | null>(null);
    const [chartLoadError, setChartLoadError] = useState<string | null>(null);
    const [botRunning, setBotRunning] = useState(false);

    const chartContainerRef = useRef<HTMLDivElement>(null);
    const chartObjectRef = useRef<IChartApi | null>(null);

    useEffect(() => {
        const fetchData = async () => {
            try {
                const acc = await invoke<AccountData>('get_account_data');
                setAccount(acc);
                setTwsError(null);
            } catch (e: any) {
                setTwsError(e.toString());
            }

            try {
                const rsk = await invoke<RiskData>('get_risk_data');
                setRisk(rsk);
            } catch (e) { }

            try {
                const cfg = await invoke<ConfigSummary>('get_config_summary');
                setConfig(cfg);
            } catch (e) { }

            try {
                const isRunning = await invoke<boolean>('get_engine_status');
                setBotRunning(isRunning);
            } catch (e) { }
        };

        fetchData();
        const interval = setInterval(fetchData, 10000);
        return () => clearInterval(interval);
    }, []);

    useEffect(() => {
        if (activeTab === 'charts' && chartContainerRef.current) {
            let isMounted = true;
            setChartLoadError(null);

            const initChart = async () => {
                if (!chartContainerRef.current) return;
                await new Promise(r => setTimeout(r, 150));
                if (!isMounted || !chartContainerRef.current) return;

                const container = chartContainerRef.current;
                try {
                    const chart = createChart(container, {
                        width: container.clientWidth,
                        height: container.clientHeight || 500,
                        layout: {
                            background: { type: ColorType.Solid, color: '#050505' },
                            textColor: '#94a3b8',
                        },
                        grid: {
                            vertLines: { color: 'rgba(255, 255, 255, 0.02)' },
                            horzLines: { color: 'rgba(255, 255, 255, 0.02)' },
                        },
                        crosshair: {
                            mode: 0,
                            vertLine: { color: 'var(--primary)', labelBackgroundColor: 'var(--primary)' },
                            horzLine: { color: 'var(--primary)', labelBackgroundColor: 'var(--primary)' },
                        },
                        timeScale: {
                            borderColor: 'rgba(255, 255, 255, 0.1)',
                            timeVisible: true,
                        },
                    });

                    // Correct v5 API usage: addSeries(CandlestickSeries, ...)
                    const series = chart.addSeries(CandlestickSeries, {
                        upColor: '#00ff88',
                        downColor: '#ff3e3e',
                        borderVisible: false,
                        wickUpColor: '#00ff88',
                        wickDownColor: '#ff3e3e',
                    });

                    chartObjectRef.current = chart;

                    const data = await invoke<ChartPoint[]>('get_chart_data', { symbol });
                    if (isMounted && data) {
                        series.setData(data.map(d => ({
                            time: d.time as any,
                            open: d.open,
                            high: d.high,
                            low: d.low,
                            close: d.close
                        })));
                        chart.timeScale().fitContent();
                    }
                } catch (err: any) {
                    if (isMounted) setChartLoadError(`Engine Error: ${err.message || err.toString()}`);
                }
            };

            initChart();

            const handleResize = () => {
                if (chartObjectRef.current && chartContainerRef.current) {
                    chartObjectRef.current.applyOptions({
                        width: chartContainerRef.current.clientWidth,
                        height: chartContainerRef.current.clientHeight
                    });
                }
            };

            window.addEventListener('resize', handleResize);
            return () => {
                isMounted = false;
                window.removeEventListener('resize', handleResize);
                if (chartObjectRef.current) {
                    chartObjectRef.current.remove();
                    chartObjectRef.current = null;
                }
            };
        }
    }, [activeTab, symbol]);

    const toggleBot = async () => {
        setLoading(true);
        try {
            if (botRunning) {
                await invoke('stop_trading');
            } else {
                await invoke('start_trading');
            }
            const isRunning = await invoke<boolean>('get_engine_status');
            setBotRunning(isRunning);
        } catch (e) {
            console.error(e);
        } finally {
            setLoading(false);
        }
    };

    const runAnalysis = async () => {
        setLoading(true);
        setIntel(null);
        try {
            const result = await invoke<IntelData>('run_intelligence', { symbol });
            setIntel(result);
        } catch (e: any) {
            console.error(e);
        } finally {
            setLoading(false);
        }
    };

    return (
        <div className="app-container">
            <nav className="sidebar">
                <div className="sidebar-brand">
                    <div style={{
                        width: '32px',
                        height: '32px',
                        background: 'black',
                        borderRadius: '8px',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        border: '1px solid rgba(255,255,255,0.1)'
                    }}>
                        <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="white" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
                            <path d="M16 4H8L4 8V12L8 16H16L20 12V8L16 4Z" />
                            <path d="M17 7L13 11L11 9L7 13" strokeWidth="2" />
                        </svg>
                    </div>
                </div>
                <div className="nav-group">
                    <div className={`nav-icon ${activeTab === 'dashboard' ? 'active' : ''}`} onClick={() => setActiveTab('dashboard')} title="Dashboard"><LayoutDashboard size={20} /></div>
                    <div className={`nav-icon ${activeTab === 'intel' ? 'active' : ''}`} onClick={() => setActiveTab('intel')} title="Intelligence"><BrainCircuit size={20} /></div>
                    <div className={`nav-icon ${activeTab === 'charts' ? 'active' : ''}`} onClick={() => setActiveTab('charts')} title="Charts"><BarChart3 size={20} /></div>
                    <div className={`nav-icon ${activeTab === 'risk' ? 'active' : ''}`} onClick={() => setActiveTab('risk')} title="Risk"><ShieldAlert size={20} /></div>
                </div>
                <div className={`nav-icon ${activeTab === 'settings' ? 'active' : ''}`} onClick={() => setActiveTab('settings')} style={{ marginTop: 'auto' }} title="Settings"><Settings size={20} /></div>
            </nav>

            <main className="main-content">
                <header className="main-header">
                    <div className="title-area">
                        <h1>Sovereign <span className="version">v4.0</span></h1>
                        {twsError ? (
                            <div className="tws-error"><AlertTriangle size={14} /> {twsError.includes("Connection") ? "TWS DISCONNECTED" : "TWS ERROR"}</div>
                        ) : (
                            <div className="tws-status">
                                <div className="status-dot"></div> CONNECTED TO IBKR
                                {botRunning && <div className="bot-active-tag"><Zap size={10} fill="currentColor" /> BOT ACTIVE</div>}
                            </div>
                        )}
                    </div>
                    <div className="ticker-search">
                        <Search size={16} className="search-icon" />
                        <input type="text" value={symbol} onChange={(e) => setSymbol(e.target.value.toUpperCase())} className="ticker-field" />
                    </div>
                </header>

                {activeTab === 'dashboard' && (
                    <div className="view fade-in">
                        <div className="stats-grid">
                            <div className="stat-card"><span className="label">EQUITY</span><div className="value">${account.equity.toLocaleString()}</div></div>
                            <div className="stat-card highlight"><span className="label">P&L</span><div className={`value ${account.pnl >= 0 ? 'up' : 'down'}`}>{account.pnl >= 0 ? '+' : ''}${account.pnl.toLocaleString()}</div></div>
                            <div className="stat-card"><span className="label">POWER</span><div className="value">${account.buying_power.toLocaleString()}</div></div>
                            <div className="stat-card"><span className="label">EXPOSURE</span><div className="value">${account.exposure.toLocaleString()}</div></div>
                        </div>

                        <div className="engine-control-card fade-in">
                            <div className="ec-info">
                                <div className={`ec-status-badge ${botRunning ? 'running' : 'stopped'}`}>
                                    {botRunning ? "AUTONOMOUS CORE ACTIVE" : "ENGINE STANDBY"}
                                </div>
                                <p>Sovereign Perceptual Engine is currently {botRunning ? 'monitoring all symbol agents' : 'awaiting manual deployment'}.</p>
                            </div>
                            <button className={`bot-toggle-btn ${botRunning ? 'stop' : 'start'}`} onClick={toggleBot} disabled={loading}>
                                {loading ? <RefreshCcw size={16} className="spin" /> : (botRunning ? 'DEACTIVATE ENGINE' : 'DEPLOY CORE BOT')}
                            </button>
                        </div>
                        <div className="order-book-card">
                            <h3>Terminal Events</h3>
                            <div className="activity-list">
                                {[
                                    { e: 'CORE', d: 'Sovereign-V4 engine initialized', t: '17:00:01', s: 'ONLINE' },
                                    { e: 'TWS', d: 'Handshake complete, polling account...', t: '17:00:05', s: 'SUCCESS' },
                                    { e: 'ALGO', d: 'Sentiment analysis stream calibrated', t: '17:00:10', s: 'READY' },
                                ].map((row, i) => (
                                    <div key={i} className="activity-row">
                                        <span className="ticker" style={{ width: '100px' }}>{row.e}</span>
                                        <span style={{ flex: 1, fontSize: '13px', color: 'var(--text-dim)' }}>{row.d}</span>
                                        <span className="status-tag">{row.s}</span>
                                    </div>
                                ))}
                            </div>
                        </div>
                    </div>
                )}

                {activeTab === 'charts' && (
                    <div className="view fade-in" style={{ height: 'calc(100% - 100px)' }}>
                        <div className="chart-wrapper">
                            <div className="chart-header">
                                <Activity size={18} /> {symbol} <span className="time-interval">TWS STREAM</span>
                                {chartLoadError && <span style={{ color: 'var(--danger)', marginLeft: 'auto', fontSize: '11px' }}><AlertTriangle size={12} /> {chartLoadError}</span>}
                            </div>
                            <div ref={chartContainerRef} className="chart-surface" style={{ background: '#090a0c' }} />
                        </div>
                    </div>
                )}

                {activeTab === 'intel' && (
                    <div className="view fade-in">
                        <div className="intel-header">
                            <h2>Intelligence Engine</h2>
                            <button onClick={runAnalysis} className="run-btn" disabled={loading}>{loading ? <RefreshCcw size={16} className="spin" /> : 'EXECUTE ANALYSIS'}</button>
                        </div>
                        {intel ? (
                            <div className="intel-grid">
                                <div className="debate-panel bull"><h4>BULLISH</h4><p>{intel.bull_arg}</p></div>
                                <div className="debate-panel bear"><h4>BEARISH</h4><p>{intel.bear_arg}</p></div>
                                <div className="judgment-panel">
                                    <div className="judg-header"><h3>VERDICT</h3><span className="bias-large">{intel.bias > 0 ? '+' : ''}{intel.bias.toFixed(2)}</span></div>
                                    <p>{intel.verdict}</p>
                                    <div className="conf-bar-wrap"><div className="conf-bar-fill" style={{ width: `${intel.confidence * 100}%` }}></div></div>
                                </div>
                            </div>
                        ) : (
                            <div className="intel-placeholder">
                                <BrainCircuit size={80} className="brain-glow" />
                                <p>Awaiting symbol activation...</p>
                                <div style={{ fontSize: '12px', color: 'rgba(255,255,255,0.3)', maxWidth: '300px', textAlign: 'center' }}>
                                    Select a symbol and execute analysis to initiate the adversarial multi-analyst debate.
                                </div>
                            </div>
                        )}
                    </div>
                )}

                {activeTab === 'risk' && risk && (
                    <div className="view fade-in">
                        <div className="risk-grid">
                            <div className="risk-card">
                                <h3>Risk Constitution</h3>
                                <div className="risk-item">
                                    <div className="ri-top"><span>Exposure utilization</span> <span>{risk.current_exposure_pct.toFixed(2)}%</span></div>
                                    <div className="ri-bar"><div className="ri-fill" style={{ width: `${(risk.current_exposure_pct / risk.exposure_limit) * 100}%` }}></div></div>
                                </div>
                                <div className="risk-item">
                                    <div className="ri-top"><span>Daily drawdown</span> <span>{risk.daily_drawdown_pct}%</span></div>
                                    <div className="ri-bar"><div className="ri-fill warning" style={{ width: `${(risk.daily_drawdown_pct / risk.daily_loss_limit) * 100}%` }}></div></div>
                                </div>
                            </div>
                            <div className="risk-card status"><ShieldAlert size={48} /><div className="safety-lvl">{risk.safety_status}</div><p>Security protocols active.</p></div>
                        </div>
                    </div>
                )}

                {activeTab === 'settings' && (
                    <div className="view fade-in">
                        {!config ? (
                            <div className="intel-placeholder"><RefreshCcw size={48} className="spin" /><p>Recalibrating terminal configuration...</p></div>
                        ) : (
                            <div className="settings-container">
                                <div className="card">
                                    <h3 className="card-title">Terminal Architecture</h3>
                                    <div className="settings-row">
                                        <div className="si-info">
                                            <label>CONFIG SOURCE</label>
                                            <p style={{ fontFamily: 'JetBrains Mono' }}>{config.config_path}</p>
                                        </div>
                                    </div>
                                    <div className="settings-row">
                                        <div className="si-info">
                                            <label>BROKER TYPE</label>
                                            <p>{config.broker_type}</p>
                                        </div>
                                        <div className="status-badge"><Lock size={12} /> ENCRYPTED</div>
                                    </div>
                                    <div className="settings-row">
                                        <div className="si-info">
                                            <label>RISK CONSTITUTION</label>
                                            <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: '15px', marginTop: '10px' }}>
                                                <div className="mini-card">
                                                    <div className="label">MAX DAILY DD</div>
                                                    <div className="value">{config.risk_max_daily_dd}%</div>
                                                </div>
                                                <div className="mini-card">
                                                    <div className="label">MAX POSITION</div>
                                                    <div className="value">{config.risk_max_pos.toFixed(2)}%</div>
                                                </div>
                                            </div>
                                        </div>
                                    </div>
                                </div>
                                <div className="card">
                                    <h3 className="card-title">Active Universe ({config.symbols.length} Assets)</h3>
                                    <div className="symbol-grid">
                                        {config.symbols.slice(0, 40).map(s => <span key={s} style={{ padding: '4px 8px', background: 'rgba(255,255,255,0.05)', borderRadius: '4px', fontSize: '11px', border: '1px solid var(--border-color)', color: 'var(--text-dim)' }}>{s}</span>)}
                                        {config.symbols.length > 40 && <span style={{ fontSize: '12px', color: 'var(--text-dim)' }}>+ {config.symbols.length - 40} more...</span>}
                                    </div>
                                </div>
                            </div>
                        )}
                    </div>
                )}
            </main>

            <style>{`
        .fade-in { animation: fadeIn 0.4s ease-out; }
        @keyframes fadeIn { from { opacity: 0; transform: translateY(10px); } to { opacity: 1; transform: translateY(0); } }
        .spin { animation: spin 2s linear infinite; }
        @keyframes spin { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
        .tws-status { display: flex; align-items: center; gap: 8px; font-size: 11px; color: var(--success); font-weight: 700; background: rgba(0,255,136,0.05); padding: 4px 12px; border-radius: 99px; }
        .status-dot { width: 6px; height: 6px; background: var(--success); border-radius: 50%; box-shadow: 0 0 8px var(--success); }
        .tws-error { display: flex; align-items: center; gap: 8px; font-size: 11px; color: var(--danger); font-weight: 700; background: rgba(255,62,62,0.05); padding: 4px 12px; border-radius: 99px; }
        .stats-grid { display: grid; grid-template-columns: repeat(4, 1fr); gap: 20px; }
        .stat-card { background: var(--bg-card); border: 1px solid var(--border-color); padding: 20px; border-radius: 12px; transition: transform 0.2s; }
        .stat-card:hover { transform: translateY(-2px); border-color: rgba(255,255,255,0.12); }
        .stat-card .label { font-size: 10px; font-weight: 800; color: var(--text-dim); }
        .stat-card .value { font-size: 24px; font-weight: 800; margin-top: 8px; }
        .stat-card.highlight { border-color: var(--primary); background: rgba(0,242,255,0.02); }
        .value.up { color: var(--success); }
        .value.down { color: var(--danger); }
        .order-book-card { margin-top: 24px; background: var(--bg-card); border: 1px solid var(--border-color); border-radius: 12px; padding: 24px; }
        .activity-list { margin-top: 16px; display: flex; flex-direction: column; gap: 12px; }
        .activity-row { display: flex; justify-content: space-between; align-items: center; padding: 12px; background: rgba(255,255,255,0.02); border-radius: 8px; }
        .chart-wrapper { height: 100%; min-height: 500px; background: #050505; border: 1px solid var(--border-color); border-radius: 16px; overflow: hidden; display: flex; flex-direction: column; }
        .chart-header { padding: 16px; border-bottom: 1px solid var(--border-color); font-size: 13px; font-weight: 700; display: flex; align-items: center; gap: 8px; background: rgba(255,255,255,0.01); }
        .chart-surface { flex: 1; width: 100%; }
        .run-btn { background: var(--primary); color: black; border: none; padding: 12px 24px; border-radius: 8px; font-weight: 800; cursor: pointer; transition: all 0.2s; }
        .run-btn:hover { filter: brightness(1.2); transform: scale(1.02); }
        .run-btn:disabled { opacity: 0.5; cursor: not-allowed; }
        
        /* Intel Tab Fixes */
        .intel-header { display: flex; justify-content: space-between; align-items: center; margin-bottom: 32px; }
        .intel-header h2 { font-size: 24px; font-weight: 900; letter-spacing: -0.02em; }
        .intel-placeholder { flex: 1; display: flex; flex-direction: column; align-items: center; justify-content: center; min-height: 400px; color: var(--text-dim); gap: 24px; opacity: 0.8; }
        .intel-placeholder p { font-size: 16px; font-weight: 500; letter-spacing: 0.02em; }
        .brain-glow { filter: drop-shadow(0 0 20px var(--primary-glow)); color: var(--primary); }
        
        .intel-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 20px; }
        .debate-panel { padding: 20px; border-radius: 12px; background: rgba(255,255,255,0.02); border-top: 4px solid var(--border-color); }
        .debate-panel.bull { border-color: var(--success); }
        .debate-panel.bear { border-color: var(--danger); }
        .judgment-panel { grid-column: span 2; padding: 24px; background: linear-gradient(to right, rgba(0,242,255,0.05), transparent); border: 1px solid var(--border-color); border-radius: 12px; }
        .bias-large { font-size: 48px; font-weight: 800; line-height: 1; }
        .conf-bar-wrap { height: 4px; background: rgba(255,255,255,0.1); border-radius: 2px; margin-top: 12px; overflow: hidden; }
        .conf-bar-fill { height: 100%; background: var(--primary); border-radius: 2px; }
        .risk-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 20px; }
        .risk-card { background: var(--bg-card); border: 1px solid var(--border-color); padding: 24px; border-radius: 12px; }
        .safety-lvl { font-size: 32px; font-weight: 900; margin: 12px 0; }
        .ri-bar { height: 6px; background: rgba(255,255,255,0.05); border-radius: 3px; margin-top: 8px; }
        .ri-fill { height: 100%; background: var(--primary); border-radius: 3px; }
        .ri-fill.warning { background: var(--danger); }
        
        /* Settings Styles */
        .settings-container { max-width: 800px; display: flex; flexDirection: column; gap: 20px; }
        .settings-row { display: flex; justify-content: space-between; padding: 20px 0; border-bottom: 1px solid var(--border-color); }
        .settings-row:last-child { border-bottom: none; }
        .si-info label { font-size: 11px; color: var(--primary); font-weight: 800; display: block; margin-bottom: 4px; }
        .si-info p { font-size: 14px; color: white; }
        .mini-card { padding: 12px; background: rgba(255,255,255,0.03); border-radius: 8px; border: 1px solid rgba(255,255,255,0.05); }
        .mini-card .label { font-size: 10px; color: var(--text-dim); margin-bottom: 4px; }
        .mini-card .value { font-size: 16px; font-weight: 800; }
        .symbol-grid { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 16px; }
        .status-badge { color: var(--success); border: 1px solid rgba(0,255,136,0.3); background: rgba(0,255,136,0.05); border-radius: 99px; padding: 4px 12px; fontSize: 11px; display: flex; align-items: center; gap: 4px; }
        
        .bot-active-tag { margin-left: 8px; font-size: 10px; color: var(--primary); background: rgba(0,242,255,0.1); padding: 2px 8px; border-radius: 4px; display: flex; align-items: center; gap: 4px; border: 1px solid rgba(0,242,255,0.2); }
        .engine-control-card { margin-top: 24px; padding: 32px; background: linear-gradient(135deg, rgba(0,242,255,0.05) 0%, rgba(0,0,0,0) 100%); border: 1px solid rgba(0,242,255,0.2); border-radius: 16px; display: flex; justify-content: space-between; align-items: center; }
        .ec-status-badge { font-size: 10px; font-weight: 900; letter-spacing: 0.1em; margin-bottom: 8px; display: inline-block; padding: 4px 12px; border-radius: 4px; }
        .ec-status-badge.running { background: rgba(0,255,136,0.1); color: var(--success); }
        .ec-status-badge.stopped { background: rgba(255,255,255,0.05); color: var(--text-dim); }
        .ec-info p { font-size: 14px; color: var(--text-dim); max-width: 400px; }
        .bot-toggle-btn { padding: 12px 32px; border-radius: 8px; font-weight: 800; border: none; cursor: pointer; transition: all 0.2s; font-size: 14px; }
        .bot-toggle-btn.start { background: var(--primary); color: black; box-shadow: 0 0 20px rgba(0,242,255,0.3); }
        .bot-toggle-btn.stop { background: rgba(255,62,62,0.1); color: var(--danger); border: 1px solid rgba(255,62,62,0.2); }
        .bot-toggle-btn:hover { transform: scale(1.05); filter: brightness(1.2); }
      `}</style>
        </div>
    );
};

export default App;
