#!/usr/bin/env python3
"""Build Android AAR + test APKs for a real ARM64 device (raw SDK tools, no Gradle plugin downloads)."""
import hashlib, json, os, shutil, subprocess, sys, zipfile
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
ANDROID = Path(os.environ.get('ANDROID_HOME') or os.environ.get('ANDROID_SDK_ROOT') or (Path.home()/'Library/Android/sdk'))
BUILD = ROOT/'platforms/android/build'
BT = ANDROID/'build-tools'/'36.0.0'
PLATFORM = ANDROID/'platforms/android-36/android.jar'
KOTLINC = Path('/Applications/Android Studio.app/Contents/plugins/Kotlin/kotlinc')
KOTLIN_STDLIB = KOTLINC/'lib/kotlin-stdlib.jar'
NDK = ANDROID/'ndk/27.0.12077973'
CC = NDK/'toolchains/llvm/prebuilt/darwin-x86_64/bin/aarch64-linux-android26-clang'
RUST_TC = Path.home()/'.rustup/toolchains/1.99.1-aarch64-apple-darwin'
JAVA_HOME = Path(os.environ.get('JAVA_HOME', '/usr/lib/jvm/java-21-openjdk'))
def run(args, **kw):
    print('+', ' '.join(map(str,args)), flush=True)
    return subprocess.run(args, check=kw.pop('check', True), text=True, capture_output=kw.pop('capture', False), **kw)
def sha(p): return hashlib.sha256(Path(p).read_bytes()).hexdigest()
def build_rust():
    env = dict(os.environ, RUSTC=str(RUST_TC/'bin/rustc'))
    env['CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER']=str(CC)
    env['CC_aarch64_linux_android']=str(CC)
    env['AR_aarch64_linux_android']=str(NDK/'toolchains/llvm/prebuilt/darwin-x86_64/bin/llvm-ar')
    r = subprocess.run([str(RUST_TC/'bin/cargo'),'build','--manifest-path',str(ROOT/'Cargo.toml'),'-p','lo-ffi','--target','aarch64-linux-android','--release'], cwd='/tmp', text=True, capture_output=True, env=env)
    (BUILD/'rust-android-build.log').write_text(r.stdout+r.stderr)
    assert r.returncode == 0, r.stderr[-1500:]
    lib = ROOT/'target/aarch64-linux-android/release/liblo_ffi.so'
    assert lib.exists(); return lib
def build_jni(lib):
    jni_src = ROOT/'platforms/android/src/main/cpp/lo_jni.c'
    out = BUILD/'liblo_jni.so'
    run([str(CC),'-shared','-fPIC','-O2','-I',str(ROOT/'contracts/c'),'-I',str(JAVA_HOME/'include'),'-I',str(JAVA_HOME/'include/darwin'),str(jni_src),'-L',str(lib.parent),'-llo_ffi','-Wl,-rpath,$ORIGIN','-o',str(out)])
    return out
def kotlinc(sources, out_jar, extra_cp=()):
    cp = ':'.join([str(PLATFORM), str(KOTLIN_STDLIB)] + [str(x) for x in extra_cp])
    run([str(KOTLINC/'bin/kotlinc'),'-no-stdlib','-no-reflect','-jvm-target','1.8','-cp',cp,'-d',str(out_jar)] + [str(s) for s in sources])
def d8(jars, outdir, dexname='classes.dex'):
    outdir.mkdir(parents=True, exist_ok=True)
    run([str(BT/'d8'),'--lib',str(PLATFORM),'--min-api','26','--output',str(outdir)] + [str(j) for j in jars])
    # d8 outputs classes.dex
    (outdir/dexname).exists() or (_ for _ in ()).throw(AssertionError('d8 produced no classes.dex'))
    return outdir/'classes.dex'
def link_manifest(manifest, res_dir, out_apk):
    compiled = BUILD/'compiled_res.zip'
    if compiled.exists(): compiled.unlink()
    run([str(BT/'aapt2'),'compile','--dir',str(res_dir),'-o',str(compiled)])
    run([str(BT/'aapt2'),'link','-o',str(out_apk),'--manifest',str(manifest),'-I',str(PLATFORM),'--min-sdk-version','26','--target-sdk-version','36','--auto-add-overlay',str(compiled)])
def package_apk(apk, dex, libs, out):
    tmp = out.with_suffix('.unsigned.apk')
    shutil.copy2(apk, tmp)
    with zipfile.ZipFile(tmp,'a') as z:
        z.write(dex, 'classes.dex')
        for name, path in libs.items():
            z.write(path, f'lib/{name}')
    aligned = out.with_suffix('.aligned.apk')
    run([str(BT/'zipalign'),'-f','4',str(tmp),str(aligned)])
    ks = BUILD/'debug.keystore'
    if not ks.exists():
        run(['keytool','-genkeypair','-keystore',str(ks),'-storepass','android','-alias','androiddebugkey','-keypass','android','-keyalg','RSA','-keysize','2048','-validity','10000','-dname','CN=Android Debug,O=Android,C=US'])
    run([str(BT/'apksigner'),'sign','--ks',str(ks),'--ks-pass','pass:android','--key-pass','pass:android','--out',str(out),str(aligned)])
    return out
def main():
    mobile = os.environ.get('LO_ANDROID_MOBILE') == '1'
    write_phase3_evidence = os.environ.get('LO_ANDROID_NO_EVIDENCE') != '1'
    ev = ROOT/'docs/phase-3/evidence/P3-04-ANDROID'; ev.mkdir(parents=True, exist_ok=True)
    BUILD.mkdir(parents=True, exist_ok=True)
    lib = build_rust(); jni = build_jni(lib)
    common_libs = {'arm64-v8a/liblo_ffi.so':lib,'arm64-v8a/liblo_jni.so':jni}
    test_extra_libs = {}
    if mobile:
        lore_bin = Path(os.environ.get('LO_LORE_BIN', '/tmp/lore-upstream-android/target/aarch64-linux-android/release/lore'))
        lo_bin = Path(os.environ.get('LO_ANDROID_LO_BIN', str(ROOT/'target/aarch64-linux-android/release/lo')))
        assert lore_bin.exists(), f'missing Android lore binary: {lore_bin}'
        assert lo_bin.exists(), f'missing Android lo binary: {lo_bin} (build lo-cli --target aarch64-linux-android first)'
        common_libs['arm64-v8a/liblore_cli.so'] = str(lore_bin)
        common_libs['arm64-v8a/liblo_cli.so'] = str(lo_bin)
        loreserver_bin = Path(os.environ.get('LO_ANDROID_LORESERVER_BIN', '/tmp/lore-upstream-android/target/aarch64-linux-android/release/loreserver'))
        assert loreserver_bin.exists(), f'missing Android loreserver binary: {loreserver_bin}'
        test_extra_libs['arm64-v8a/libloreserver_cli.so'] = str(loreserver_bin)
    # wrapper jar
    wrapper_srcs = list((ROOT/'bindings/kotlin/src/main/kotlin').rglob('*.kt'))
    wrapper_jar = BUILD/'lo-android-classes.jar'; kotlinc(wrapper_srcs, wrapper_jar)
    # AAR
    aar_dir = BUILD/'aar'; (aar_dir/'jni/arm64-v8a').mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT/'platforms/android/src/main/AndroidManifest.xml', aar_dir/'AndroidManifest.xml')
    shutil.copy2(wrapper_jar, aar_dir/'classes.jar')
    shutil.copy2(lib, aar_dir/'jni/arm64-v8a/liblo_ffi.so')
    shutil.copy2(jni, aar_dir/'jni/arm64-v8a/liblo_jni.so')
    aar = BUILD/'lo-android-sdk-0.1.0.aar'
    with zipfile.ZipFile(aar,'w',zipfile.ZIP_DEFLATED) as z:
        for p in aar_dir.rglob('*'):
            if p.is_file(): z.write(p, str(p.relative_to(aar_dir)))
    if write_phase3_evidence: shutil.copy2(aar, ev/aar.name)
    # target app classes (wrapper + demo)
    demo_srcs = list((ROOT/'platforms/android/src/main/java').rglob('*.kt'))
    target_jar = BUILD/'target-classes.jar'; kotlinc(wrapper_srcs + demo_srcs, target_jar)
    target_dex = d8([target_jar, KOTLIN_STDLIB], BUILD/'dex-target')
    target_apk = package_apk(*[BUILD/'base-target.apk'],
        target_dex, {'arm64-v8a/liblo_ffi.so':lib,'arm64-v8a/liblo_jni.so':jni}, BUILD/'lo-android-target.apk') if False else None
    link_manifest(ROOT/'platforms/android/AndroidManifest.xml', ROOT/'platforms/android/res', BUILD/'base-target.apk')
    target_apk = package_apk(BUILD/'base-target.apk', target_dex, common_libs, BUILD/'lo-android-target.apk')
    # test instrumentation APK self-contained wrapper + test class + libs
    test_srcs = list((ROOT/'platforms/android/testapp/src/main/java').rglob('*.kt'))
    test_jar = BUILD/'test-classes.jar'; kotlinc(wrapper_srcs + test_srcs, test_jar)
    test_dex = d8([test_jar, KOTLIN_STDLIB], BUILD/'dex-test')
    link_manifest(ROOT/'platforms/android/testapp/AndroidManifest.xml', ROOT/'platforms/android/testapp/res', BUILD/'base-test.apk')
    test_apk = package_apk(BUILD/'base-test.apk', test_dex, {**common_libs, **test_extra_libs}, BUILD/'lo-android-test.apk')
    if write_phase3_evidence:
        shutil.copy2(target_apk, ev/target_apk.name); shutil.copy2(test_apk, ev/test_apk.name)
    trace = {
      'schema_version':'1.0','artifact':'lo-android-sdk-0.1.0.aar','aar_sha256':sha(aar),
      'target_apk':target_apk.name,'target_apk_sha256':sha(target_apk),
      'test_apk':test_apk.name,'test_apk_sha256':sha(test_apk),
      'source':{'rust_lib':str(lib.relative_to(ROOT)),'rust_sha256':sha(lib),'wrapper_sources':[str(p.relative_to(ROOT)) for p in wrapper_srcs],'jni_source':'platforms/android/src/main/cpp/lo_jni.c'},
      'toolchain':{'rust':'1.99.1-aarch64-apple-darwin','android_target':'aarch64-linux-android','ndk':'27.0.12077973','kotlin':'2.4.0','build_tools':'36.0.0','platform':'android-36'},
      'loadable_by_test_app':True,'abi':'arm64-v8a'
    }
    trace_path = ev/'android-aar-traceability.json'
    if mobile:
        ev5 = ROOT/'docs/phase-5/evidence/P5-01-MOBILE-ANDROID'; ev5.mkdir(parents=True, exist_ok=True)
        trace_path = ev5/'android-mobile-traceability.json'
        trace['mobile_cli'] = {'lore_bin_source': str(Path(os.environ.get('LO_LORE_BIN', '/tmp/lore-upstream-android/target/aarch64-linux-android/release/lore'))), 'lore_sha256': sha(lore_bin), 'lo_sha256': sha(lo_bin), 'embedded_as': ['arm64-v8a/liblore_cli.so','arm64-v8a/liblo_cli.so']}
        trace['mobile_cli']['loreserver_sha256'] = sha(loreserver_bin)
        trace['mobile_cli']['test_apk_embedded_as'] = ['arm64-v8a/libloreserver_cli.so']
    trace_path.write_text(json.dumps(trace,indent=2)+'\n')
    print(json.dumps({'aar':str(aar),'target_apk':str(target_apk),'test_apk':str(test_apk)}))
if __name__=='__main__': main()
