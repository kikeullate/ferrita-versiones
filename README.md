# Versiones de Ferrita OS

Aquí mira cada Ferrita si hay una versión nueva. No hay nada que descargar a mano.

- `indice`: la última versión, firmada.
- `listas/`: qué archivos tiene cada versión y su suma SHA-256.
- `objetos/`: los archivos que han cambiado desde la 0.5.0, comprimidos.

Cada equipo comprueba la firma y las sumas antes de instalar nada.

## Código del kernel

El kernel de Ferrita es Linux 7.3.11 (GPL-2.0), de [kernel.org](https://cdn.kernel.org/pub/linux/kernel/v7.x/linux-7.3.11.tar.xz), con los parches y la configuración de la carpeta `kernel/`. Para compilarlo: aplica los `.patch` con `patch -p1`, copia `config` como `.config` y ejecuta `make LLVM=1`.
