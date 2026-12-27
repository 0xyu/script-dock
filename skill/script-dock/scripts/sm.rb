#!/usr/bin/ruby
# Command-line access to ScriptDock's config. Values of parameters are never printed.
Encoding.default_external = Encoding.default_internal = Encoding::UTF_8
require 'yaml'
require 'json'
require 'shellwords'
require 'fileutils'

# Same rule as the app: fall back to the config of its old name, Script Manager.
CONFIG = ENV['SM_CONFIG'] || begin
  paths = %w[script-dock script-manager].map { |n| File.expand_path("~/.config/#{n}/config.yaml") }
  paths.find { |p| File.exist?(p) } || paths[0]
end
USAGE = <<~U
  sm.rb list
  sm.rb show PROJECT
  sm.rb run PROJECT SCRIPT [--group G] [--env ENVIRONMENT] [--with KEY]... [--set K=V]... [--yes] [-- ARGS...]
  sm.rb add-script PROJECT NAME (--file PATH | --cmd CMD) [--group G] [--confirm]
  sm.rb set-param ENVIRONMENT KEY=VALUE     (non-secret values only)
U

def die(msg)
  warn "sm: #{msg}"
  exit 2
end

def load_config
  YAML.safe_load(File.read(CONFIG)) || {}
rescue Errno::ENOENT
  die "no config at #{CONFIG}; open ScriptDock once to create it"
end

# Like the app, saving rewrites the file, so hand-written comments are lost.
def save(cfg)
  backup = "#{CONFIG}.agent.bak"
  FileUtils.cp(CONFIG, backup)
  File.chmod(0o600, backup)
  tmp = "#{CONFIG}.tmp#{$$}"
  File.open(tmp, 'w', File.stat(CONFIG).mode & 0o777) { |f| f.write(YAML.dump(cfg, line_width: -1)) }
  File.rename(tmp, CONFIG)
  puts "saved (previous version: #{backup}). Press Cmd+R in ScriptDock to reload."
end

# The app's optional activity log (src-tauri/src/audit.rs): same files and fields.
# Only written if the user turned it on. Names only, never values or commands.
def audit(action, details)
  settings = File.expand_path('~/Library/Application Support/ScriptDock/settings.json')
  on = begin
    JSON.parse(File.read(settings))['audit_log'] == true
  rescue StandardError
    false
  end
  return unless on
  now = Time.now
  dir = File.expand_path('~/Library/Logs/ScriptDock')
  FileUtils.mkdir_p(dir, mode: 0o700)
  entry = { time: now.strftime('%Y-%m-%dT%H:%M:%S%:z'), source: 'agent', action: action }.merge(details.compact)
  File.open(File.join(dir, "audit-#{now.strftime('%Y-%m')}.jsonl"), File::WRONLY | File::CREAT | File::APPEND, 0o600) do |f|
    f.syswrite(JSON.generate(entry) + "\n")
  end
rescue StandardError => e
  warn "sm: could not write the activity log: #{e.message}"
end

# Scripts are named as in the app: GROUP/NAME, and npm:NAME for package.json scripts.
def target(project, group, name)
  { project: project, script: group ? "#{group}/#{name}" : name }
end

def named(list, name, what)
  (list || []).find { |x| x['name'] == name } ||
    die("no #{what} #{name.inspect}; have: #{(list || []).map { |x| x['name'] }.join(', ')}")
end

def expand(path, base)
  path.start_with?('~') ? File.expand_path(path) : File.expand_path(path, base)
end

def npm_scripts(dir)
  JSON.parse(File.read(File.join(dir, 'package.json')))['scripts'] || {}
rescue StandardError
  {}
end

def package_manager(dir)
  has = ->(f) { File.exist?(File.join(dir, f)) }
  return 'bun' if has['bun.lockb'] || has['bun.lock']
  return 'pnpm' if has['pnpm-lock.yaml']
  has['yarn.lock'] ? 'yarn' : 'npm'
end

# Every script of a project with its resolved directory and env (project < group < script).
def scripts_of(project)
  root = expand(project['cwd'], Dir.home)
  sets = [[nil, root, project['env'] || {}, project]]
  (project['groups'] || []).each do |g|
    sets << [g['name'], g['cwd'] ? expand(g['cwd'], root) : root, (project['env'] || {}).merge(g['env'] || {}), g]
  end
  sets.flat_map do |group, dir, env, src|
    own = (src['scripts'] || []).map do |s|
      { name: s['name'], group: group || s['group'], dir: s['cwd'] ? expand(s['cwd'], dir) : dir,
        env: env.merge(s['env'] || {}), args: s['args'] || [], confirm: s['confirm'], cmd: s['cmd'], file: s['file'] }
    end
    npm = src['npm'] ? npm_scripts(dir).keys : []
    own + npm.map { |n| { name: n, group: group, dir: dir, env: env, args: [], npm: n } }
  end
end

def kind(s)
  s[:npm] ? 'npm' : (s[:cmd] ? 'cmd' : "file #{s[:file]}")
end

def file_argv(path)
  case File.extname(path).downcase
  when '.sh', '.bash' then ['/bin/bash', path]
  when '.zsh' then ['/bin/zsh', path]
  when '.ps1' then ['pwsh', '-NoLogo', '-NoProfile', '-File', path]
  when '.py' then ['python3', path]
  when '.js', '.mjs', '.cjs' then ['node', path]
  else [path]
  end
end

def take(args, flag)
  i = args.index(flag) or return nil
  args.delete_at(i)
  args.delete_at(i) || die("#{flag} needs a value")
end

def pair(text)
  k, v = text.split('=', 2)
  die "expected KEY=VALUE" unless v && k =~ /\A[A-Za-z_][A-Za-z0-9_]*\z/
  [k, v]
end

args = ARGV.dup
split = args.index('--')
extra = split ? args.slice!(split..-1).drop(1) : nil
command = args.shift

case command
when 'list'
  cfg = load_config
  (cfg['projects'] || []).each do |p|
    puts "#{p['name']}  scripts=#{scripts_of(p).size}  environments=#{(p['environments'] || []).join(',')}"
  end
when 'show'
  cfg = load_config
  p = named(cfg['projects'], args[0], 'project')
  puts "project: #{p['name']}", "cwd: #{expand(p['cwd'], Dir.home)}", 'scripts:'
  scripts_of(p).each do |s|
    puts "  #{s[:group] ? "[#{s[:group]}] " : ''}#{s[:name]}  (#{kind(s)})#{s[:confirm] ? '  CONFIRM' : ''}" \
         "#{s[:env].empty? ? '' : "  env: #{s[:env].keys.join(', ')}"}"
  end
  puts 'environments (first is default; values hidden):'
  (p['environments'] || []).each do |n|
    e = (cfg['environments'] || []).find { |x| x['name'] == n }
    puts "  #{n}: #{e ? (e['params'] || {}).keys.map { |k| (e['optional'] || []).include?(k) ? "#{k} (off by default)" : k }.join(', ') : 'MISSING'}"
  end
when 'run'
  cfg = load_config
  group = take(args, '--group')
  env_name = take(args, '--env')
  sets = []
  while (s = take(args, '--set')) do sets << pair(s) end
  with = []
  while (k = take(args, '--with')) do with << k end
  yes = args.delete('--yes')
  die USAGE unless args.size == 2
  p = named(cfg['projects'], args[0], 'project')
  found = scripts_of(p).select { |s| s[:name] == args[1] && (group.nil? || s[:group] == group) }
  die "no script #{args[1].inspect} in #{args[0]}" if found.empty?
  die "several scripts match; pass --group (#{found.map { |s| s[:group] || 'none' }.join(', ')})" if found.size > 1
  s = found[0]
  bound = p['environments'] || []
  die "environment #{env_name} is not bound to #{p['name']}; bound: #{bound.join(', ')}" if env_name && !bound.include?(env_name)
  env_name ||= bound[0]
  if s[:confirm] && !yes
    die "#{s[:name]} is marked confirm (environment: #{env_name || 'none'}); get the user's OK, then add --yes"
  end
  environment = env_name ? named(cfg['environments'], env_name, 'environment') : {}
  params = environment['params'] || {}
  unknown = with - params.keys
  die "no parameter #{unknown.join(', ')} in environment #{env_name || 'none'}" if unknown.any?
  off = (environment['optional'] || []) - with
  params = params.reject { |k, _| off.include?(k) }
  env = s[:env].merge(params).merge(sets.to_h).map { |k, v| [k, v.to_s] }.to_h
  run_args = (extra || s[:args]).map(&:to_s)
  argv =
    if s[:cmd] || s[:npm]
      shell = cfg['shell'] || ENV['SHELL'] || '/bin/zsh'
      pm = package_manager(s[:dir])
      line = s[:cmd] || "#{pm} run #{s[:npm].shellescape}"
      line += ' --' if s[:npm] && pm == 'npm' && !run_args.empty?
      [shell, '-c', ([line] + run_args.map(&:shellescape)).join(' ')]
    elsif s[:file]
      file_argv(expand(s[:file], s[:dir])) + run_args
    else
      die "#{s[:name]} has neither cmd nor file"
    end
  die "directory does not exist: #{s[:dir]}" unless File.directory?(s[:dir])
  warn "sm: running #{p['name']}/#{s[:name]} (environment: #{env_name || 'none'})"
  warn "sm: skipped optional parameters: #{off.join(', ')}" if off.any?
  who = target(p['name'], s[:group], s[:npm] ? "npm:#{s[:name]}" : s[:name])
  # exec replaces this process, so the exit code and duration can't be logged.
  audit('script.start', who.merge(environment: env_name, params: env.keys.sort, pid: $$))
  begin
    exec(env, [argv[0], argv[0]], *argv[1..-1], chdir: s[:dir])
  rescue SystemCallError => e
    audit('script.start_failed', who.merge(pid: $$))
    die "cannot start #{argv[0]}: #{e.message}"
  end
when 'add-script'
  cfg = load_config
  file, cmd, group = take(args, '--file'), take(args, '--cmd'), take(args, '--group')
  confirm = args.delete('--confirm')
  die USAGE unless args.size == 2 && [file, cmd].compact.size == 1
  p = named(cfg['projects'], args[0], 'project')
  die "#{args[1]} already exists" if scripts_of(p).any? { |s| s[:name] == args[1] && s[:group] == group }
  root = expand(p['cwd'], Dir.home)
  g = (p['groups'] || []).find { |x| x['name'] == group }
  base = g && g['cwd'] ? expand(g['cwd'], root) : root
  die "file not found: #{expand(file, base)}" if file && !File.file?(expand(file, base))
  entry = { 'name' => args[1], (file ? 'file' : 'cmd') => file || cmd }
  entry['confirm'] = true if confirm
  if g
    (g['scripts'] ||= []) << entry
  else
    entry['group'] = group if group
    (p['scripts'] ||= []) << entry
  end
  save(cfg)
  audit('script.create', target(p['name'], group, args[1]))
when 'set-param'
  cfg = load_config
  die USAGE unless args.size == 2
  k, v = pair(args[1])
  die "#{k} looks like a secret; ask the user to set it in the app (Environments)" if k =~ /SECRET|TOKEN|PASSW|PRIVATE|CREDENTIAL|API_?KEY|ACCESS_KEY/i
  (named(cfg['environments'], args[0], 'environment')['params'] ||= {})[k] = v
  save(cfg)
  audit('environment.update', environment: args[0], params: [k])
else
  die USAGE
end
