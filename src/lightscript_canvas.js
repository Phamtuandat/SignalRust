(() => {
    const { id, width, height, parameters, screen, audio } = JSON.parse(__signalConfig);
    const identity = () => [1, 0, 0, 1, 0, 0];
    const draw = __signalDraw;
    const blit = globalThis.__signalBlit;
    const filter = globalThis.__signalFilter;
    delete globalThis.__signalDraw;
    delete globalThis.__signalConfig;
    delete globalThis.__signalBlit;
    delete globalThis.__signalFilter;
    let matrix = identity();
    let style = '#000000';
    let alpha = 1;
    let path = [];
    let zoom = 1;
    let cssFilter = '';
    const saved = [];

    function transform(a, b, c, d, x, y) {
        const [ma, mb, mc, md, mx, my] = matrix;
        if (![a, b, c, d, x, y].every(Number.isFinite)) return;
        matrix = [ma*a+mc*b, mb*a+md*b, ma*c+mc*d, mb*c+md*d, ma*x+mc*y+mx, mb*x+md*y+my];
    }

    const context = {
        get fillStyle() { return style; },
        set fillStyle(value) { if (typeof value === 'string') style = value; },
        get globalAlpha() { return alpha; },
        set globalAlpha(value) { if (Number.isFinite(value) && value >= 0 && value <= 1) alpha = value; },
        fillRect(x, y, w, h) { draw([x,y,w,h], matrix, style, alpha, false); },
        clearRect(x, y, w, h) { draw([x,y,w,h], matrix, style, 1, true); },
        beginPath() { path = []; },
        rect(x, y, w, h) { path.push([[x,y,w,h], matrix]); },
        fill() { for (const [rect, transform] of path) draw(rect, transform, style, alpha, false); },
        save() { saved.push([matrix, style, alpha]); },
        restore() { if (saved.length) [matrix, style, alpha] = saved.pop(); },
        translate(x, y) { transform(1,0,0,1,x,y); },
        scale(x, y) { transform(x,0,0,y,0,0); },
        rotate(radians) { const c = Math.cos(radians), s = Math.sin(radians); transform(c,s,-s,c,0,0); },
        transform,
        setTransform(a, b, c, d, x, y) { matrix = [a,b,c,d,x,y]; },
        resetTransform() { matrix = identity(); },
    };
    if (screen) {
        context.putImageData = (image, x, y) => {
            const { data, width, height } = image;
            blit(new Uint8Array(data.buffer, data.byteOffset, data.byteLength), width, height, Math.trunc(x), Math.trunc(y), zoom);
        };
    }
    const canvas = Object.freeze({
        width, height, id,
        style: {
            get filter() { return cssFilter; },
            set filter(value) { cssFilter = String(value); if (filter) filter(cssFilter); },
        },
        parentElement: Object.freeze({classList: Object.freeze({
            add(name) { if (name === 'scaled') zoom = 2; },
            remove(name) { if (name === 'scaled') zoom = 1; },
        })}),
        getContext(kind) {
            if (kind !== '2d') throw new Error('Only a 2D canvas is supported');
            return context;
        },
    });
    context.canvas = canvas;
    let clock = 0;
    let nextId = 0;
    let callbacks = new Map();
    let running = null;
    const ignoreLog = () => {};
    Object.assign(globalThis, {
        window: globalThis,
        console: Object.freeze({log: ignoreLog, info: ignoreLog, warn: ignoreLog, error: ignoreLog, debug: ignoreLog, clear: ignoreLog}),
        document: Object.freeze({
            getElementById(name) { return name === id ? canvas : null; },
            querySelector(selector) { return selector === 'canvas' || selector === '#' + id ? canvas : null; },
        }),
        performance: Object.freeze({now: () => clock}),
        requestAnimationFrame(fn) {
            if (typeof fn !== 'function') throw new TypeError('Animation callback must be a function');
            callbacks.set(++nextId, fn);
            return nextId;
        },
        cancelAnimationFrame(key) { callbacks.delete(key); if (running) running.delete(key); },
    });
    for (const [name, value] of Object.entries(parameters)) {
        if (name in globalThis) throw new Error('Lightscript parameter conflicts with global: ' + name);
        globalThis[name] = value;
    }
    const host = {};
    let parametersInitialized = false;
    if (screen) {
        const zone = {};
        host.zone = zone;
        globalThis.ImageData = function(data, width, height) {
            if (!(data instanceof Uint8ClampedArray) || data.length !== 4*width*height) {
                throw new TypeError('Invalid ImageData buffer');
            }
            this.data = data;
            this.width = width;
            this.height = height;
        };
        Object.defineProperty(globalThis, '__signalScreen', {value: (imagedata, hue, saturation, lightness) => {
            Object.assign(zone, {imagedata, hue, saturation, lightness});
        }});
    }
    if (audio) {
        const levels = {};
        host.audio = levels;
        Object.defineProperty(globalThis, '__signalAudio', {value: (level, width, density, freq) => {
            Object.assign(levels, {level, width, density, freq});
        }});
    }
    if (screen || audio) globalThis.engine = Object.freeze(host);
    Object.defineProperty(globalThis, '__signalFrame', { value: time => {
        clock = time;
        if (!parametersInitialized) {
            parametersInitialized = true;
            for (const name of Object.keys(parameters)) {
                const changed = globalThis['on' + name + 'Changed'];
                if (typeof changed === 'function') changed();
            }
        }
        running = callbacks;
        callbacks = new Map();
        try { for (const fn of running.values()) fn(clock); }
        finally { running = null; }
    }});
})();
