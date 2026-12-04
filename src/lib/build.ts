import type { BuildAction } from './types';

export const BUILD_ACTIONS: { action: BuildAction; label: string; hint: string }[] = [
  { action: 'clean', label: 'Clean', hint: 'mvn clean / gradle clean' },
  { action: 'cleanCompile', label: 'Clean & Compile', hint: 'mvn clean test-compile / gradle clean classes testClasses' },
  { action: 'cleanInstall', label: 'Clean & Install (sin tests)', hint: 'mvn clean install -DskipTests / gradle clean build -x test' },
  { action: 'build', label: 'Build completo', hint: 'mvn clean package / gradle clean build' },
];

export const actionLabel = (a: BuildAction) => BUILD_ACTIONS.find((x) => x.action === a)?.label ?? a;

/** Estado final de un servicio efímero de build: `null` mientras no haya terminado. */
export function buildOutcome(state: string | undefined, exitCode: number | null | undefined): 'ok' | 'failed' | null {
  if (state !== 'stopped' && state !== 'error') return null;
  return exitCode === 0 ? 'ok' : 'failed';
}
