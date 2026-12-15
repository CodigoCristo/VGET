# rookie 0.5.6 dentro de vget

Copia de [rookie](https://github.com/thewh1teagle/rookie) 0.5.6 (licencia MIT,
ver `MIT-LICENSE.txt`) con tres cambios:

- Sin Internet Explorer: usaba libesedb (C, LGPL), que no compila con MinGW.
- Sin Restart Manager: en Windows rookie cerraba a la fuerza el navegador que
  tenía bloqueadas sus cookies y no lo volvía a abrir. vget pide cerrarlo.
- Sin `build.rs`: llamaba a `git` para poner el commit en `version()`.
